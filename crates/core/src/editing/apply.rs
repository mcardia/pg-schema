//! Apply functions for schema lifecycle (`specs/model-editing/tasks.md`
//! task 5), tables / columns (task 6), constraints (task 7), indexes
//! (task 8), views / materialized views (task 9), functions /
//! procedures / triggers (task 10), sequences / enums / domains /
//! composites (task 11), and extensions / partitions / RLS policies
//! (task 12).
//!
//! Pure functions over the existing [`SchemaModel`] list (and, for
//! extensions, the database-scoped [`crate::model::Extension`] list). This is the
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
//! Index create appends [`EntityDraft::Index`]'s index to the parent
//! (`draft.schema` + `draft.table` name). The parent is a table if one
//! matches that name, otherwise a materialized view — the same lookup
//! order as `parent_column_names` in the contradictory-definition
//! checker. Index update replaces the index whose
//! [`crate::model::EntityId`] matches the draft index on that parent.
//! View create appends [`EntityDraft::View`]'s view to the owning schema
//! (looked up by draft schema name). View update replaces the view whose
//! [`crate::model::EntityId`] matches the draft view, preserving sibling
//! views. Materialized-view create and update follow the same schema
//! lookup and EntityId replace, carrying the draft's `indexes` as the
//! new value. The view / materialized-view `definition` is an unstructured
//! SQL body: apply stores it as-is and does not parse it. Function
//! create appends [`EntityDraft::Function`]'s function to the owning
//! schema; procedure create does the same for [`EntityDraft::Procedure`].
//! Overloads that share a name but have different
//! [`crate::model::EntityId`]s are both appendable. Function and
//! procedure update replace by draft EntityId, never by name — catalog
//! [`super::EntityRef`] is schema+name+kind and does not encode a
//! routine signature. The function / procedure `source_code` is stored
//! as-is (not parsed). Trigger create appends to the parent table
//! (`draft.schema` + `draft.table` name). Trigger update replaces the
//! trigger whose EntityId matches the draft trigger. Reconstruction
//! goes through [`SchemaModel::new`],
//! [`crate::model::Table::new`], and
//! [`crate::model::MaterializedView::new`]. Sequence create appends
//! [`EntityDraft::Sequence`] to the owning schema; enum, domain, and
//! composite create do the same for their draft entities. Update
//! replaces by draft [`crate::model::EntityId`], never by
//! [`super::EntityRef`] name. Domain `check_constraints` travel with
//! [`crate::model::DomainType`] (they are not [`EntityDraft::Constraint`])
//! and are reconstructed as the draft carries them. Sequence `owned_by`
//! is copied as-is and not rewritten. Expressions are not parsed.
//! Extension create appends [`EntityDraft::Extension`] to the
//! database-scoped extensions list (`&mut Vec<Extension>`), not a
//! schema array — [`SchemaModel`] has no extensions field. Extension
//! update replaces by draft EntityId. Partition create appends the
//! draft's [`Table`] to the owning schema's `tables()` (partitions live
//! in the same list as reverse-engineering). Parent context is
//! `draft.schema` + `draft.parent_table`; apply does not create a second
//! table list. Partition update replaces that Table by EntityId and
//! preserves sibling tables. RLS-policy create appends to the parent
//! table (`draft.schema` + `draft.table` name). RLS-policy update
//! replaces by draft policy EntityId; reconstruction goes through
//! [`crate::model::Table::new`] then [`SchemaModel::new`]. Table
//! `rowSecurityEnabled` / `rowSecurityForced` are not this operation
//! (those fields live on [`crate::model::Table`] and would be a table
//! Update). Expressions on policies and partition bounds are stored
//! as-is and not parsed.
//!
//! Schema, table, and column renames preserve explicit internal references
//! and structured column lists through identity-based rename maps. External
//! references and arbitrary SQL bodies/expressions remain verbatim.
//!
//! ## Delete is not this function
//!
//! [`EditOperation::Delete`] of a schema, table, column, constraint,
//! index, view, materialized view, function, procedure, trigger,
//! sequence, enum, domain, composite, extension, partition, or RLS
//! policy is owned by the cascade task (task 14: dangling FKs / views,
//! schema delete as full-content impact). These entry points return a
//! typed `*DeleteNotApplied` error rather than succeeding as a silent
//! no-op or cascading. Function and procedure delete is not resolved
//! by name either: [`super::EntityRef`] cannot distinguish overloads.

use thiserror::Error;

use crate::model::{
    Column, CompositeType, Constraint, DomainType, EnumType, Extension, Function, Index,
    MaterializedView, ObjectName, Procedure, RlsPolicy, SchemaModel, Sequence, Table, Trigger,
    View,
};

use super::{EditOperation, EntityDraft, EntityKind, SchemaDraft};

/// Failures from [`apply_schema`]. Display is for logs only — the UI
/// maps each variant to an i18n key
/// (`docs/standards/logging-errors.md`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApplySchemaError {
    /// A dependent SQL field cannot be rebound safely during rename.
    #[error("rename requires rewriting entity {entity} field {field}")]
    UnsupportedRename { entity: String, field: String },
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
    /// A dependent SQL field cannot be rebound safely during rename.
    #[error("rename requires rewriting entity {entity} field {field}")]
    UnsupportedRename { entity: String, field: String },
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

/// Failures from [`apply_index`]. Display is for logs only — the UI
/// maps each variant to an i18n key
/// (`docs/standards/logging-errors.md`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApplyIndexError {
    /// The draft named a schema that is not in the list.
    #[error("schema {name} is not in the model")]
    SchemaNotFound { name: String },
    /// An index create or update named a parent table or materialized
    /// view that is not in that schema.
    #[error("parent {name} is not in schema {schema}")]
    ParentNotFound { schema: String, name: String },
    /// [`EditOperation::Update`] named an index [`crate::model::EntityId`]
    /// that is not on the parent.
    #[error("index {id} is not in the model")]
    IndexNotFound { id: String },
    /// Index delete is owned by the cascade task; this function does
    /// not apply it.
    #[error("index delete is not applied by this function")]
    IndexDeleteNotApplied { name: String },
    /// The operation is not an index create or update.
    #[error("operation is not an index create or update")]
    NotIndex { kind: EntityKind },
}

/// Failures from [`apply_view`]. Display is for logs only — the UI
/// maps each variant to an i18n key
/// (`docs/standards/logging-errors.md`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApplyViewError {
    /// A dependent SQL field cannot be rebound safely during rename.
    #[error("rename requires rewriting entity {entity} field {field}")]
    UnsupportedRename { entity: String, field: String },
    /// The draft named a schema that is not in the list.
    #[error("schema {name} is not in the model")]
    SchemaNotFound { name: String },
    /// [`EditOperation::Update`] named a view [`crate::model::EntityId`]
    /// that is not in the owning schema.
    #[error("view {id} is not in the model")]
    ViewNotFound { id: String },
    /// View delete is owned by the cascade task; this function does
    /// not apply it.
    #[error("view delete is not applied by this function")]
    ViewDeleteNotApplied { name: String },
    /// The operation is not a view create or update.
    #[error("operation is not a view create or update")]
    NotView { kind: EntityKind },
}

/// Failures from [`apply_materialized_view`]. Display is for logs only —
/// the UI maps each variant to an i18n key
/// (`docs/standards/logging-errors.md`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApplyMaterializedViewError {
    /// A dependent SQL field cannot be rebound safely during rename.
    #[error("rename requires rewriting entity {entity} field {field}")]
    UnsupportedRename { entity: String, field: String },
    /// The draft named a schema that is not in the list.
    #[error("schema {name} is not in the model")]
    SchemaNotFound { name: String },
    /// [`EditOperation::Update`] named a materialized-view
    /// [`crate::model::EntityId`] that is not in the owning schema.
    #[error("materialized view {id} is not in the model")]
    MaterializedViewNotFound { id: String },
    /// Materialized-view delete is owned by the cascade task; this
    /// function does not apply it.
    #[error("materialized view delete is not applied by this function")]
    MaterializedViewDeleteNotApplied { name: String },
    /// The operation is not a materialized-view create or update.
    #[error("operation is not a materialized view create or update")]
    NotMaterializedView { kind: EntityKind },
}

/// Failures from [`apply_function`]. Display is for logs only — the UI
/// maps each variant to an i18n key
/// (`docs/standards/logging-errors.md`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApplyFunctionError {
    /// A dependent SQL field cannot be rebound safely during rename.
    #[error("rename requires rewriting entity {entity} field {field}")]
    UnsupportedRename { entity: String, field: String },
    /// The draft named a schema that is not in the list.
    #[error("schema {name} is not in the model")]
    SchemaNotFound { name: String },
    /// [`EditOperation::Update`] named a function [`crate::model::EntityId`]
    /// that is not in the owning schema.
    #[error("function {id} is not in the model")]
    FunctionNotFound { id: String },
    /// Function delete is owned by the cascade task; this function does
    /// not apply it.
    #[error("function delete is not applied by this function")]
    FunctionDeleteNotApplied { name: String },
    /// The operation is not a function create or update.
    #[error("operation is not a function create or update")]
    NotFunction { kind: EntityKind },
}

/// Failures from [`apply_procedure`]. Display is for logs only — the UI
/// maps each variant to an i18n key
/// (`docs/standards/logging-errors.md`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApplyProcedureError {
    /// A dependent SQL field cannot be rebound safely during rename.
    #[error("rename requires rewriting entity {entity} field {field}")]
    UnsupportedRename { entity: String, field: String },
    /// The draft named a schema that is not in the list.
    #[error("schema {name} is not in the model")]
    SchemaNotFound { name: String },
    /// [`EditOperation::Update`] named a procedure [`crate::model::EntityId`]
    /// that is not in the owning schema.
    #[error("procedure {id} is not in the model")]
    ProcedureNotFound { id: String },
    /// Procedure delete is owned by the cascade task; this function does
    /// not apply it.
    #[error("procedure delete is not applied by this function")]
    ProcedureDeleteNotApplied { name: String },
    /// The operation is not a procedure create or update.
    #[error("operation is not a procedure create or update")]
    NotProcedure { kind: EntityKind },
}

/// Failures from [`apply_trigger`]. Display is for logs only — the UI
/// maps each variant to an i18n key
/// (`docs/standards/logging-errors.md`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApplyTriggerError {
    /// The draft named a schema that is not in the list.
    #[error("schema {name} is not in the model")]
    SchemaNotFound { name: String },
    /// A trigger create or update named a parent table that is not in
    /// that schema.
    #[error("table {name} is not in schema {schema}")]
    ParentTableNotFound { schema: String, name: String },
    /// [`EditOperation::Update`] named a trigger [`crate::model::EntityId`]
    /// that is not on the parent table.
    #[error("trigger {id} is not in the model")]
    TriggerNotFound { id: String },
    /// Trigger delete is owned by the cascade task; this function does
    /// not apply it.
    #[error("trigger delete is not applied by this function")]
    TriggerDeleteNotApplied { name: String },
    /// The operation is not a trigger create or update.
    #[error("operation is not a trigger create or update")]
    NotTrigger { kind: EntityKind },
}

/// Failures from [`apply_sequence`]. Display is for logs only — the UI
/// maps each variant to an i18n key
/// (`docs/standards/logging-errors.md`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApplySequenceError {
    /// A dependent SQL field cannot be rebound safely during rename.
    #[error("rename requires rewriting entity {entity} field {field}")]
    UnsupportedRename { entity: String, field: String },
    /// The draft named a schema that is not in the list.
    #[error("schema {name} is not in the model")]
    SchemaNotFound { name: String },
    /// [`EditOperation::Update`] named a sequence [`crate::model::EntityId`]
    /// that is not in the owning schema.
    #[error("sequence {id} is not in the model")]
    SequenceNotFound { id: String },
    /// Sequence delete is owned by the cascade task; this function does
    /// not apply it.
    #[error("sequence delete is not applied by this function")]
    SequenceDeleteNotApplied { name: String },
    /// The operation is not a sequence create or update.
    #[error("operation is not a sequence create or update")]
    NotSequence { kind: EntityKind },
}

/// Failures from [`apply_enum`]. Display is for logs only — the UI
/// maps each variant to an i18n key
/// (`docs/standards/logging-errors.md`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApplyEnumError {
    /// A dependent SQL field cannot be rebound safely during rename.
    #[error("rename requires rewriting entity {entity} field {field}")]
    UnsupportedRename { entity: String, field: String },
    /// The draft named a schema that is not in the list.
    #[error("schema {name} is not in the model")]
    SchemaNotFound { name: String },
    /// [`EditOperation::Update`] named an enum [`crate::model::EntityId`]
    /// that is not in the owning schema.
    #[error("enum {id} is not in the model")]
    EnumNotFound { id: String },
    /// Enum delete is owned by the cascade task; this function does
    /// not apply it.
    #[error("enum delete is not applied by this function")]
    EnumDeleteNotApplied { name: String },
    /// The operation is not an enum create or update.
    #[error("operation is not an enum create or update")]
    NotEnum { kind: EntityKind },
}

/// Failures from [`apply_domain`]. Display is for logs only — the UI
/// maps each variant to an i18n key
/// (`docs/standards/logging-errors.md`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApplyDomainError {
    /// A dependent SQL field cannot be rebound safely during rename.
    #[error("rename requires rewriting entity {entity} field {field}")]
    UnsupportedRename { entity: String, field: String },
    /// The draft named a schema that is not in the list.
    #[error("schema {name} is not in the model")]
    SchemaNotFound { name: String },
    /// [`EditOperation::Update`] named a domain [`crate::model::EntityId`]
    /// that is not in the owning schema.
    #[error("domain {id} is not in the model")]
    DomainNotFound { id: String },
    /// Domain delete is owned by the cascade task; this function does
    /// not apply it.
    #[error("domain delete is not applied by this function")]
    DomainDeleteNotApplied { name: String },
    /// The operation is not a domain create or update.
    #[error("operation is not a domain create or update")]
    NotDomain { kind: EntityKind },
}

/// Failures from [`apply_composite`]. Display is for logs only — the UI
/// maps each variant to an i18n key
/// (`docs/standards/logging-errors.md`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApplyCompositeError {
    /// A dependent SQL field cannot be rebound safely during rename.
    #[error("rename requires rewriting entity {entity} field {field}")]
    UnsupportedRename { entity: String, field: String },
    /// The draft named a schema that is not in the list.
    #[error("schema {name} is not in the model")]
    SchemaNotFound { name: String },
    /// [`EditOperation::Update`] named a composite [`crate::model::EntityId`]
    /// that is not in the owning schema.
    #[error("composite {id} is not in the model")]
    CompositeNotFound { id: String },
    /// Composite delete is owned by the cascade task; this function does
    /// not apply it.
    #[error("composite delete is not applied by this function")]
    CompositeDeleteNotApplied { name: String },
    /// The operation is not a composite create or update.
    #[error("operation is not a composite create or update")]
    NotComposite { kind: EntityKind },
}

/// Failures from [`apply_extension`]. Display is for logs only — the UI
/// maps each variant to an i18n key
/// (`docs/standards/logging-errors.md`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApplyExtensionError {
    /// [`EditOperation::Update`] named an extension [`crate::model::EntityId`]
    /// that is not in the extensions list.
    #[error("extension {id} is not in the model")]
    ExtensionNotFound { id: String },
    /// Extension delete is owned by the cascade task; this function does
    /// not apply it.
    #[error("extension delete is not applied by this function")]
    ExtensionDeleteNotApplied { name: String },
    /// The operation is not an extension create or update.
    #[error("operation is not an extension create or update")]
    NotExtension { kind: EntityKind },
}

/// Failures from [`apply_partition`]. Display is for logs only — the UI
/// maps each variant to an i18n key
/// (`docs/standards/logging-errors.md`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApplyPartitionError {
    /// A dependent SQL field cannot be rebound safely during rename.
    #[error("rename requires rewriting entity {entity} field {field}")]
    UnsupportedRename { entity: String, field: String },
    /// The draft named a schema that is not in the list.
    #[error("schema {name} is not in the model")]
    SchemaNotFound { name: String },
    /// A partition create or update named a parent table that is not in
    /// that schema.
    #[error("table {name} is not in schema {schema}")]
    ParentTableNotFound { schema: String, name: String },
    /// [`EditOperation::Update`] named a partition [`crate::model::EntityId`]
    /// that is not in the owning schema.
    #[error("partition {id} is not in the model")]
    PartitionNotFound { id: String },
    /// Partition delete is owned by the cascade task; this function does
    /// not apply it.
    #[error("partition delete is not applied by this function")]
    PartitionDeleteNotApplied { name: String },
    /// The operation is not a partition create or update.
    #[error("operation is not a partition create or update")]
    NotPartition { kind: EntityKind },
}

/// Failures from [`apply_rls_policy`]. Display is for logs only — the UI
/// maps each variant to an i18n key
/// (`docs/standards/logging-errors.md`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApplyRlsPolicyError {
    /// The draft named a schema that is not in the list.
    #[error("schema {name} is not in the model")]
    SchemaNotFound { name: String },
    /// An RLS-policy create or update named a parent table that is not
    /// in that schema.
    #[error("table {name} is not in schema {schema}")]
    ParentTableNotFound { schema: String, name: String },
    /// [`EditOperation::Update`] named an RLS-policy [`crate::model::EntityId`]
    /// that is not on the parent table.
    #[error("rls policy {id} is not in the model")]
    RlsPolicyNotFound { id: String },
    /// RLS-policy delete is owned by the cascade task; this function does
    /// not apply it.
    #[error("rls policy delete is not applied by this function")]
    RlsPolicyDeleteNotApplied { name: String },
    /// The operation is not an RLS-policy create or update.
    #[error("operation is not an rls policy create or update")]
    NotRlsPolicy { kind: EntityKind },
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
            let rename = super::rename::Rename::schema(&schemas[position], draft.name());
            rename
                .apply_candidate(schemas, position, updated)
                .map_err(|(entity, field)| ApplySchemaError::UnsupportedRename { entity, field })?;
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
            let rename = super::rename::Rename::table(schema, &tables[table_position], table);
            tables[table_position] = table.clone();
            let updated = with_tables(&schemas[position], tables);
            rename
                .apply_candidate(schemas, position, updated)
                .map_err(|(entity, field)| ApplyTableColumnError::UnsupportedRename {
                    entity,
                    field,
                })?;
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

/// Apply an index create or update to `schemas`.
///
/// Create: [`EntityDraft::Index`] is appended to the parent
/// (`draft.schema` + `draft.table` name). The parent is looked up as a
/// table first, then as a materialized view. Update: the index whose
/// [`crate::model::EntityId`] matches the draft index is replaced on
/// that parent; sibling indexes and every other parent field are copied
/// unchanged. Delete is [`ApplyIndexError::IndexDeleteNotApplied`].
pub fn apply_index(schemas: &mut [SchemaModel], op: &EditOperation) -> Result<(), ApplyIndexError> {
    match op {
        EditOperation::Create(EntityDraft::Index {
            schema,
            table,
            index,
        }) => replace_index_on_parent(schemas, schema, table, IndexApply::Append(index)),
        EditOperation::Update {
            target,
            draft:
                EntityDraft::Index {
                    schema,
                    table,
                    index,
                },
        } if target.kind() == EntityKind::Index => {
            replace_index_on_parent(schemas, schema, table, IndexApply::Replace(index))
        }
        EditOperation::Delete(target) if target.kind() == EntityKind::Index => {
            Err(ApplyIndexError::IndexDeleteNotApplied {
                name: target.name().as_str().to_string(),
            })
        }
        other => Err(ApplyIndexError::NotIndex { kind: other.kind() }),
    }
}

/// Apply a view create or update to `schemas`.
///
/// Create: [`EntityDraft::View`] is appended to the schema named by
/// `draft.schema`. An absent schema is [`ApplyViewError::SchemaNotFound`],
/// not an implicit schema create. Update: the view whose
/// [`crate::model::EntityId`] matches the draft view is replaced;
/// sibling views and every other entity array on the schema are copied
/// unchanged. The draft `definition` is stored as-is (unstructured SQL
/// body; not parsed). Lookup uses the draft [`crate::model::EntityId`],
/// not the [`super::EntityRef`] name. Delete is
/// [`ApplyViewError::ViewDeleteNotApplied`].
pub fn apply_view(schemas: &mut [SchemaModel], op: &EditOperation) -> Result<(), ApplyViewError> {
    match op {
        EditOperation::Create(EntityDraft::View { schema, view }) => {
            let position = view_schema_position(schemas, schema)?;
            let mut views = schemas[position].views().to_vec();
            views.push(view.clone());
            schemas[position] = with_views(&schemas[position], views);
            Ok(())
        }
        EditOperation::Update {
            target,
            draft: EntityDraft::View { schema, view },
        } if target.kind() == EntityKind::View => {
            let position = view_schema_position(schemas, schema)?;
            let mut views = schemas[position].views().to_vec();
            let view_position = views
                .iter()
                .position(|existing| existing.id() == view.id())
                .ok_or_else(|| ApplyViewError::ViewNotFound {
                    id: view.id().as_str().to_string(),
                })?;
            let rename = super::rename::Rename::view(schema, &views[view_position], view);
            views[view_position] = view.clone();
            let updated = with_views(&schemas[position], views);
            rename
                .apply_candidate(schemas, position, updated)
                .map_err(|(entity, field)| ApplyViewError::UnsupportedRename { entity, field })?;
            Ok(())
        }
        EditOperation::Delete(target) if target.kind() == EntityKind::View => {
            Err(ApplyViewError::ViewDeleteNotApplied {
                name: target.name().as_str().to_string(),
            })
        }
        other => Err(ApplyViewError::NotView { kind: other.kind() }),
    }
}

/// Apply a materialized-view create or update to `schemas`.
///
/// Create: [`EntityDraft::MaterializedView`] is appended to the schema
/// named by `draft.schema`. Update: the materialized view whose
/// [`crate::model::EntityId`] matches the draft is replaced; sibling
/// materialized views and every other entity array are copied unchanged.
/// The draft is the new value, including `indexes` and the unstructured
/// `definition` SQL body (not parsed). Delete is
/// [`ApplyMaterializedViewError::MaterializedViewDeleteNotApplied`].
pub fn apply_materialized_view(
    schemas: &mut [SchemaModel],
    op: &EditOperation,
) -> Result<(), ApplyMaterializedViewError> {
    match op {
        EditOperation::Create(EntityDraft::MaterializedView {
            schema,
            materialized_view,
        }) => {
            let position = matview_schema_position(schemas, schema)?;
            let mut materialized_views = schemas[position].materialized_views().to_vec();
            materialized_views.push(materialized_view.clone());
            schemas[position] = with_materialized_views(&schemas[position], materialized_views);
            Ok(())
        }
        EditOperation::Update {
            target,
            draft:
                EntityDraft::MaterializedView {
                    schema,
                    materialized_view,
                },
        } if target.kind() == EntityKind::MaterializedView => {
            let position = matview_schema_position(schemas, schema)?;
            let mut materialized_views = schemas[position].materialized_views().to_vec();
            let view_position = materialized_views
                .iter()
                .position(|existing| existing.id() == materialized_view.id())
                .ok_or_else(|| ApplyMaterializedViewError::MaterializedViewNotFound {
                    id: materialized_view.id().as_str().to_string(),
                })?;
            let rename = super::rename::Rename::materialized_view(
                schema,
                &materialized_views[view_position],
                materialized_view,
            );
            materialized_views[view_position] = materialized_view.clone();
            let updated = with_materialized_views(&schemas[position], materialized_views);
            rename
                .apply_candidate(schemas, position, updated)
                .map_err(
                    |(entity, field)| ApplyMaterializedViewError::UnsupportedRename {
                        entity,
                        field,
                    },
                )?;
            Ok(())
        }
        EditOperation::Delete(target) if target.kind() == EntityKind::MaterializedView => Err(
            ApplyMaterializedViewError::MaterializedViewDeleteNotApplied {
                name: target.name().as_str().to_string(),
            },
        ),
        other => Err(ApplyMaterializedViewError::NotMaterializedView { kind: other.kind() }),
    }
}

/// Apply a function create or update to `schemas`.
///
/// Create: [`EntityDraft::Function`] is appended to the schema named by
/// `draft.schema`. An absent schema is [`ApplyFunctionError::SchemaNotFound`],
/// not an implicit schema create. Overloads that share a name but have
/// different [`crate::model::EntityId`]s are both appendable. Update: the
/// function whose EntityId matches the draft function is replaced;
/// sibling functions (including overload siblings of the same name) and
/// every other entity array on the schema are copied unchanged. The
/// draft `source_code` is stored as-is (unstructured SQL/PL body; not
/// parsed). Lookup uses the draft EntityId, not the [`super::EntityRef`]
/// name — that ref does not encode a routine signature. Delete is
/// [`ApplyFunctionError::FunctionDeleteNotApplied`].
pub fn apply_function(
    schemas: &mut [SchemaModel],
    op: &EditOperation,
) -> Result<(), ApplyFunctionError> {
    match op {
        EditOperation::Create(EntityDraft::Function { schema, function }) => {
            let position = function_schema_position(schemas, schema)?;
            let mut functions = schemas[position].functions().to_vec();
            functions.push(function.clone());
            schemas[position] = with_functions(&schemas[position], functions);
            Ok(())
        }
        EditOperation::Update {
            target,
            draft: EntityDraft::Function { schema, function },
        } if target.kind() == EntityKind::Function => {
            let position = function_schema_position(schemas, schema)?;
            let mut functions = schemas[position].functions().to_vec();
            let function_position = functions
                .iter()
                .position(|existing| existing.id() == function.id())
                .ok_or_else(|| ApplyFunctionError::FunctionNotFound {
                    id: function.id().as_str().to_string(),
                })?;
            let rename = super::rename::Rename::function(
                schema,
                &functions[function_position],
                function,
                &functions,
            );
            functions[function_position] = function.clone();
            let updated = with_functions(&schemas[position], functions);
            rename
                .apply_candidate(schemas, position, updated)
                .map_err(|(entity, field)| ApplyFunctionError::UnsupportedRename {
                    entity,
                    field,
                })?;
            Ok(())
        }
        EditOperation::Delete(target) if target.kind() == EntityKind::Function => {
            Err(ApplyFunctionError::FunctionDeleteNotApplied {
                name: target.name().as_str().to_string(),
            })
        }
        other => Err(ApplyFunctionError::NotFunction { kind: other.kind() }),
    }
}

/// Apply a procedure create or update to `schemas`.
///
/// Create: [`EntityDraft::Procedure`] is appended to the schema named by
/// `draft.schema`. Overloads that share a name but have different
/// [`crate::model::EntityId`]s are both appendable. Update: the
/// procedure whose EntityId matches the draft procedure is replaced;
/// sibling procedures (including overload siblings) are copied unchanged.
/// The draft `source_code` is stored as-is (not parsed). Lookup uses the
/// draft EntityId, not the [`super::EntityRef`] name. Delete is
/// [`ApplyProcedureError::ProcedureDeleteNotApplied`].
pub fn apply_procedure(
    schemas: &mut [SchemaModel],
    op: &EditOperation,
) -> Result<(), ApplyProcedureError> {
    match op {
        EditOperation::Create(EntityDraft::Procedure { schema, procedure }) => {
            let position = procedure_schema_position(schemas, schema)?;
            let mut procedures = schemas[position].procedures().to_vec();
            procedures.push(procedure.clone());
            schemas[position] = with_procedures(&schemas[position], procedures);
            Ok(())
        }
        EditOperation::Update {
            target,
            draft: EntityDraft::Procedure { schema, procedure },
        } if target.kind() == EntityKind::Procedure => {
            let position = procedure_schema_position(schemas, schema)?;
            let mut procedures = schemas[position].procedures().to_vec();
            let procedure_position = procedures
                .iter()
                .position(|existing| existing.id() == procedure.id())
                .ok_or_else(|| ApplyProcedureError::ProcedureNotFound {
                    id: procedure.id().as_str().to_string(),
                })?;
            let rename = super::rename::Rename::procedure(
                schema,
                &procedures[procedure_position],
                procedure,
            );
            procedures[procedure_position] = procedure.clone();
            let updated = with_procedures(&schemas[position], procedures);
            rename
                .apply_candidate(schemas, position, updated)
                .map_err(|(entity, field)| ApplyProcedureError::UnsupportedRename {
                    entity,
                    field,
                })?;
            Ok(())
        }
        EditOperation::Delete(target) if target.kind() == EntityKind::Procedure => {
            Err(ApplyProcedureError::ProcedureDeleteNotApplied {
                name: target.name().as_str().to_string(),
            })
        }
        other => Err(ApplyProcedureError::NotProcedure { kind: other.kind() }),
    }
}

/// Apply a trigger create or update to `schemas`.
///
/// Create: [`EntityDraft::Trigger`] is appended to the parent table
/// (`draft.schema` + `draft.table` name). Update: the trigger whose
/// [`crate::model::EntityId`] matches the draft trigger is replaced on
/// that parent table; sibling triggers and every other table field are
/// copied unchanged. Delete is
/// [`ApplyTriggerError::TriggerDeleteNotApplied`].
pub fn apply_trigger(
    schemas: &mut [SchemaModel],
    op: &EditOperation,
) -> Result<(), ApplyTriggerError> {
    match op {
        EditOperation::Create(EntityDraft::Trigger {
            schema,
            table,
            trigger,
        }) => replace_trigger_on_parent(schemas, schema, table, TriggerApply::Append(trigger)),
        EditOperation::Update {
            target,
            draft:
                EntityDraft::Trigger {
                    schema,
                    table,
                    trigger,
                },
        } if target.kind() == EntityKind::Trigger => {
            replace_trigger_on_parent(schemas, schema, table, TriggerApply::Replace(trigger))
        }
        EditOperation::Delete(target) if target.kind() == EntityKind::Trigger => {
            Err(ApplyTriggerError::TriggerDeleteNotApplied {
                name: target.name().as_str().to_string(),
            })
        }
        other => Err(ApplyTriggerError::NotTrigger { kind: other.kind() }),
    }
}

/// Apply a sequence create or update to `schemas`.
///
/// Create: [`EntityDraft::Sequence`] is appended to the schema named by
/// `draft.schema`. An absent schema is [`ApplySequenceError::SchemaNotFound`],
/// not an implicit schema create. Update: the sequence whose
/// [`crate::model::EntityId`] matches the draft sequence is replaced;
/// sibling sequences and every other entity array on the schema are
/// copied unchanged. The draft `owned_by` [`crate::model::Reference`] is
/// stored as-is and not rewritten. Delete is
/// [`ApplySequenceError::SequenceDeleteNotApplied`].
pub fn apply_sequence(
    schemas: &mut [SchemaModel],
    op: &EditOperation,
) -> Result<(), ApplySequenceError> {
    match op {
        EditOperation::Create(EntityDraft::Sequence { schema, sequence }) => {
            let position = sequence_schema_position(schemas, schema)?;
            let mut sequences = schemas[position].sequences().to_vec();
            sequences.push(sequence.clone());
            schemas[position] = with_sequences(&schemas[position], sequences);
            Ok(())
        }
        EditOperation::Update {
            target,
            draft: EntityDraft::Sequence { schema, sequence },
        } if target.kind() == EntityKind::Sequence => {
            let position = sequence_schema_position(schemas, schema)?;
            let mut sequences = schemas[position].sequences().to_vec();
            let sequence_position = sequences
                .iter()
                .position(|existing| existing.id() == sequence.id())
                .ok_or_else(|| ApplySequenceError::SequenceNotFound {
                    id: sequence.id().as_str().to_string(),
                })?;
            let rename =
                super::rename::Rename::sequence(schema, &sequences[sequence_position], sequence);
            sequences[sequence_position] = sequence.clone();
            let updated = with_sequences(&schemas[position], sequences);
            rename
                .apply_candidate(schemas, position, updated)
                .map_err(|(entity, field)| ApplySequenceError::UnsupportedRename {
                    entity,
                    field,
                })?;
            Ok(())
        }
        EditOperation::Delete(target) if target.kind() == EntityKind::Sequence => {
            Err(ApplySequenceError::SequenceDeleteNotApplied {
                name: target.name().as_str().to_string(),
            })
        }
        other => Err(ApplySequenceError::NotSequence { kind: other.kind() }),
    }
}

/// Apply an enum create or update to `schemas`.
///
/// Create: [`EntityDraft::Enum`] is appended to the schema named by
/// `draft.schema`. Update: the enum whose [`crate::model::EntityId`]
/// matches the draft enum is replaced; sibling enums and every other
/// entity array are copied unchanged. Value order is the draft's own
/// (not reordered). Delete is [`ApplyEnumError::EnumDeleteNotApplied`].
pub fn apply_enum(schemas: &mut [SchemaModel], op: &EditOperation) -> Result<(), ApplyEnumError> {
    match op {
        EditOperation::Create(EntityDraft::Enum { schema, enum_type }) => {
            let position = enum_schema_position(schemas, schema)?;
            let mut enum_types = schemas[position].enum_types().to_vec();
            enum_types.push(enum_type.clone());
            schemas[position] = with_enum_types(&schemas[position], enum_types);
            Ok(())
        }
        EditOperation::Update {
            target,
            draft: EntityDraft::Enum { schema, enum_type },
        } if target.kind() == EntityKind::Enum => {
            let position = enum_schema_position(schemas, schema)?;
            let mut enum_types = schemas[position].enum_types().to_vec();
            let enum_position = enum_types
                .iter()
                .position(|existing| existing.id() == enum_type.id())
                .ok_or_else(|| ApplyEnumError::EnumNotFound {
                    id: enum_type.id().as_str().to_string(),
                })?;
            let rename =
                super::rename::Rename::enum_type(schema, &enum_types[enum_position], enum_type);
            enum_types[enum_position] = enum_type.clone();
            let updated = with_enum_types(&schemas[position], enum_types);
            rename
                .apply_candidate(schemas, position, updated)
                .map_err(|(entity, field)| ApplyEnumError::UnsupportedRename { entity, field })?;
            Ok(())
        }
        EditOperation::Delete(target) if target.kind() == EntityKind::Enum => {
            Err(ApplyEnumError::EnumDeleteNotApplied {
                name: target.name().as_str().to_string(),
            })
        }
        other => Err(ApplyEnumError::NotEnum { kind: other.kind() }),
    }
}

/// Apply a domain create or update to `schemas`.
///
/// Create: [`EntityDraft::Domain`] is appended to the schema named by
/// `draft.schema`. Update: the domain whose [`crate::model::EntityId`]
/// matches the draft domain is replaced; sibling domains and every other
/// entity array are copied unchanged. Domain CHECK constraints travel
/// with the [`crate::model::DomainType`] draft (they are not
/// [`EntityDraft::Constraint`]) and are reconstructed as the draft
/// carries them. Expressions are not parsed. Delete is
/// [`ApplyDomainError::DomainDeleteNotApplied`].
pub fn apply_domain(
    schemas: &mut [SchemaModel],
    op: &EditOperation,
) -> Result<(), ApplyDomainError> {
    match op {
        EditOperation::Create(EntityDraft::Domain {
            schema,
            domain_type,
        }) => {
            let position = domain_schema_position(schemas, schema)?;
            let mut domain_types = schemas[position].domain_types().to_vec();
            domain_types.push(domain_type.clone());
            schemas[position] = with_domain_types(&schemas[position], domain_types);
            Ok(())
        }
        EditOperation::Update {
            target,
            draft:
                EntityDraft::Domain {
                    schema,
                    domain_type,
                },
        } if target.kind() == EntityKind::Domain => {
            let position = domain_schema_position(schemas, schema)?;
            let mut domain_types = schemas[position].domain_types().to_vec();
            let domain_position = domain_types
                .iter()
                .position(|existing| existing.id() == domain_type.id())
                .ok_or_else(|| ApplyDomainError::DomainNotFound {
                    id: domain_type.id().as_str().to_string(),
                })?;
            let rename =
                super::rename::Rename::domain(schema, &domain_types[domain_position], domain_type);
            domain_types[domain_position] = domain_type.clone();
            let updated = with_domain_types(&schemas[position], domain_types);
            rename
                .apply_candidate(schemas, position, updated)
                .map_err(|(entity, field)| ApplyDomainError::UnsupportedRename { entity, field })?;
            Ok(())
        }
        EditOperation::Delete(target) if target.kind() == EntityKind::Domain => {
            Err(ApplyDomainError::DomainDeleteNotApplied {
                name: target.name().as_str().to_string(),
            })
        }
        other => Err(ApplyDomainError::NotDomain { kind: other.kind() }),
    }
}

/// Apply a composite create or update to `schemas`.
///
/// Create: [`EntityDraft::Composite`] is appended to the schema named by
/// `draft.schema`. Update: the composite whose [`crate::model::EntityId`]
/// matches the draft composite is replaced; sibling composites and every
/// other entity array are copied unchanged. Attributes are the draft's
/// own. Delete is [`ApplyCompositeError::CompositeDeleteNotApplied`].
pub fn apply_composite(
    schemas: &mut [SchemaModel],
    op: &EditOperation,
) -> Result<(), ApplyCompositeError> {
    match op {
        EditOperation::Create(EntityDraft::Composite {
            schema,
            composite_type,
        }) => {
            let position = composite_schema_position(schemas, schema)?;
            let mut composite_types = schemas[position].composite_types().to_vec();
            composite_types.push(composite_type.clone());
            schemas[position] = with_composite_types(&schemas[position], composite_types);
            Ok(())
        }
        EditOperation::Update {
            target,
            draft:
                EntityDraft::Composite {
                    schema,
                    composite_type,
                },
        } if target.kind() == EntityKind::Composite => {
            let position = composite_schema_position(schemas, schema)?;
            let mut composite_types = schemas[position].composite_types().to_vec();
            let composite_position = composite_types
                .iter()
                .position(|existing| existing.id() == composite_type.id())
                .ok_or_else(|| ApplyCompositeError::CompositeNotFound {
                    id: composite_type.id().as_str().to_string(),
                })?;
            let rename = super::rename::Rename::composite(
                schema,
                &composite_types[composite_position],
                composite_type,
            );
            composite_types[composite_position] = composite_type.clone();
            let updated = with_composite_types(&schemas[position], composite_types);
            rename
                .apply_candidate(schemas, position, updated)
                .map_err(|(entity, field)| ApplyCompositeError::UnsupportedRename {
                    entity,
                    field,
                })?;
            Ok(())
        }
        EditOperation::Delete(target) if target.kind() == EntityKind::Composite => {
            Err(ApplyCompositeError::CompositeDeleteNotApplied {
                name: target.name().as_str().to_string(),
            })
        }
        other => Err(ApplyCompositeError::NotComposite { kind: other.kind() }),
    }
}

/// Apply an extension create or update to `extensions`.
///
/// Create: [`EntityDraft::Extension`] is appended to the database-scoped
/// list. This is not a schema array — [`SchemaModel`] has no extensions
/// field. Update: the extension whose [`crate::model::EntityId`] matches
/// the draft is replaced; sibling extensions are copied unchanged.
/// Lookup uses the draft EntityId, not the [`super::EntityRef`] name.
/// Delete is [`ApplyExtensionError::ExtensionDeleteNotApplied`].
pub fn apply_extension(
    extensions: &mut Vec<Extension>,
    op: &EditOperation,
) -> Result<(), ApplyExtensionError> {
    match op {
        EditOperation::Create(EntityDraft::Extension(extension)) => {
            extensions.push(extension.clone());
            Ok(())
        }
        EditOperation::Update {
            target,
            draft: EntityDraft::Extension(extension),
        } if target.kind() == EntityKind::Extension => {
            let position = extensions
                .iter()
                .position(|existing| existing.id() == extension.id())
                .ok_or_else(|| ApplyExtensionError::ExtensionNotFound {
                    id: extension.id().as_str().to_string(),
                })?;
            extensions[position] = extension.clone();
            Ok(())
        }
        EditOperation::Delete(target) if target.kind() == EntityKind::Extension => {
            Err(ApplyExtensionError::ExtensionDeleteNotApplied {
                name: target.name().as_str().to_string(),
            })
        }
        other => Err(ApplyExtensionError::NotExtension { kind: other.kind() }),
    }
}

/// Apply a partition create or update to `schemas`.
///
/// Create: [`EntityDraft::Partition`]'s [`Table`] is appended to the
/// schema named by `draft.schema` (partitions live in
/// [`SchemaModel::tables`], the same list reverse-engineering writes).
/// The parent table (`draft.parent_table`) must already exist in that
/// schema; apply does not create a second table list. An absent schema
/// is [`ApplyPartitionError::SchemaNotFound`]; an absent parent is
/// [`ApplyPartitionError::ParentTableNotFound`]. Update: the table whose
/// [`crate::model::EntityId`] matches the draft partition is replaced;
/// sibling tables (including the parent) and every other entity array
/// are copied unchanged. Lookup uses the draft EntityId, not the
/// [`super::EntityRef`] name. Delete is
/// [`ApplyPartitionError::PartitionDeleteNotApplied`].
pub fn apply_partition(
    schemas: &mut [SchemaModel],
    op: &EditOperation,
) -> Result<(), ApplyPartitionError> {
    match op {
        EditOperation::Create(EntityDraft::Partition {
            schema,
            parent_table,
            partition,
        }) => replace_partition_in_schema(
            schemas,
            schema,
            parent_table,
            PartitionApply::Append(partition),
        ),
        EditOperation::Update {
            target,
            draft:
                EntityDraft::Partition {
                    schema,
                    parent_table,
                    partition,
                },
        } if target.kind() == EntityKind::Partition => replace_partition_in_schema(
            schemas,
            schema,
            parent_table,
            PartitionApply::Replace(partition),
        ),
        EditOperation::Delete(target) if target.kind() == EntityKind::Partition => {
            Err(ApplyPartitionError::PartitionDeleteNotApplied {
                name: target.name().as_str().to_string(),
            })
        }
        other => Err(ApplyPartitionError::NotPartition { kind: other.kind() }),
    }
}

/// Apply an RLS-policy create or update to `schemas`.
///
/// Create: [`EntityDraft::RlsPolicy`] is appended to the parent table
/// (`draft.schema` + `draft.table` name). Update: the policy whose
/// [`crate::model::EntityId`] matches the draft policy is replaced on
/// that parent table; sibling policies and every other table field —
/// including [`crate::model::RowSecurity`] flags — are copied unchanged.
/// Delete is [`ApplyRlsPolicyError::RlsPolicyDeleteNotApplied`].
pub fn apply_rls_policy(
    schemas: &mut [SchemaModel],
    op: &EditOperation,
) -> Result<(), ApplyRlsPolicyError> {
    match op {
        EditOperation::Create(EntityDraft::RlsPolicy {
            schema,
            table,
            policy,
        }) => replace_rls_policy_on_parent(schemas, schema, table, RlsPolicyApply::Append(policy)),
        EditOperation::Update {
            target,
            draft:
                EntityDraft::RlsPolicy {
                    schema,
                    table,
                    policy,
                },
        } if target.kind() == EntityKind::RlsPolicy => {
            replace_rls_policy_on_parent(schemas, schema, table, RlsPolicyApply::Replace(policy))
        }
        EditOperation::Delete(target) if target.kind() == EntityKind::RlsPolicy => {
            Err(ApplyRlsPolicyError::RlsPolicyDeleteNotApplied {
                name: target.name().as_str().to_string(),
            })
        }
        other => Err(ApplyRlsPolicyError::NotRlsPolicy { kind: other.kind() }),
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
    let updated = with_columns(&tables[table_position], columns);
    let rename = super::rename::Rename::table(schema_name, &tables[table_position], &updated);
    tables[table_position] = updated;
    let updated = with_tables(&schemas[schema_position], tables);
    rename
        .apply_candidate(schemas, schema_position, updated)
        .map_err(|(entity, field)| ApplyTableColumnError::UnsupportedRename { entity, field })?;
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

enum TriggerApply<'a> {
    Append(&'a Trigger),
    Replace(&'a Trigger),
}

fn replace_trigger_on_parent(
    schemas: &mut [SchemaModel],
    schema_name: &ObjectName,
    table_name: &ObjectName,
    apply: TriggerApply<'_>,
) -> Result<(), ApplyTriggerError> {
    let schema_position = schemas
        .iter()
        .position(|schema| schema.name() == schema_name)
        .ok_or_else(|| ApplyTriggerError::SchemaNotFound {
            name: schema_name.as_str().to_string(),
        })?;
    let mut tables = schemas[schema_position].tables().to_vec();
    let table_position = tables
        .iter()
        .position(|existing| existing.name() == table_name)
        .ok_or_else(|| ApplyTriggerError::ParentTableNotFound {
            schema: schema_name.as_str().to_string(),
            name: table_name.as_str().to_string(),
        })?;
    let mut triggers = tables[table_position].triggers().to_vec();
    match apply {
        TriggerApply::Append(trigger) => triggers.push(trigger.clone()),
        TriggerApply::Replace(trigger) => {
            let trigger_position = triggers
                .iter()
                .position(|existing| existing.id() == trigger.id())
                .ok_or_else(|| ApplyTriggerError::TriggerNotFound {
                    id: trigger.id().as_str().to_string(),
                })?;
            triggers[trigger_position] = trigger.clone();
        }
    }
    tables[table_position] = with_triggers(&tables[table_position], triggers);
    schemas[schema_position] = with_tables(&schemas[schema_position], tables);
    Ok(())
}

enum PartitionApply<'a> {
    Append(&'a Table),
    Replace(&'a Table),
}

fn replace_partition_in_schema(
    schemas: &mut [SchemaModel],
    schema_name: &ObjectName,
    parent_table: &ObjectName,
    apply: PartitionApply<'_>,
) -> Result<(), ApplyPartitionError> {
    let schema_position = schemas
        .iter()
        .position(|schema| schema.name() == schema_name)
        .ok_or_else(|| ApplyPartitionError::SchemaNotFound {
            name: schema_name.as_str().to_string(),
        })?;
    let mut tables = schemas[schema_position].tables().to_vec();
    if !tables
        .iter()
        .any(|existing| existing.name() == parent_table)
    {
        return Err(ApplyPartitionError::ParentTableNotFound {
            schema: schema_name.as_str().to_string(),
            name: parent_table.as_str().to_string(),
        });
    }
    let mut rename = None;
    match apply {
        PartitionApply::Append(partition) => tables.push(partition.clone()),
        PartitionApply::Replace(partition) => {
            let partition_position = tables
                .iter()
                .position(|existing| existing.id() == partition.id())
                .ok_or_else(|| ApplyPartitionError::PartitionNotFound {
                    id: partition.id().as_str().to_string(),
                })?;
            rename = Some(super::rename::Rename::table(
                schema_name,
                &tables[partition_position],
                partition,
            ));
            tables[partition_position] = partition.clone();
        }
    }
    let updated = with_tables(&schemas[schema_position], tables);
    if let Some(rename) = rename {
        rename
            .apply_candidate(schemas, schema_position, updated)
            .map_err(|(entity, field)| ApplyPartitionError::UnsupportedRename { entity, field })?;
    } else {
        schemas[schema_position] = updated;
    }
    Ok(())
}

enum RlsPolicyApply<'a> {
    Append(&'a RlsPolicy),
    Replace(&'a RlsPolicy),
}

fn replace_rls_policy_on_parent(
    schemas: &mut [SchemaModel],
    schema_name: &ObjectName,
    table_name: &ObjectName,
    apply: RlsPolicyApply<'_>,
) -> Result<(), ApplyRlsPolicyError> {
    let schema_position = schemas
        .iter()
        .position(|schema| schema.name() == schema_name)
        .ok_or_else(|| ApplyRlsPolicyError::SchemaNotFound {
            name: schema_name.as_str().to_string(),
        })?;
    let mut tables = schemas[schema_position].tables().to_vec();
    let table_position = tables
        .iter()
        .position(|existing| existing.name() == table_name)
        .ok_or_else(|| ApplyRlsPolicyError::ParentTableNotFound {
            schema: schema_name.as_str().to_string(),
            name: table_name.as_str().to_string(),
        })?;
    let mut policies = tables[table_position].rls_policies().to_vec();
    match apply {
        RlsPolicyApply::Append(policy) => policies.push(policy.clone()),
        RlsPolicyApply::Replace(policy) => {
            let policy_position = policies
                .iter()
                .position(|existing| existing.id() == policy.id())
                .ok_or_else(|| ApplyRlsPolicyError::RlsPolicyNotFound {
                    id: policy.id().as_str().to_string(),
                })?;
            policies[policy_position] = policy.clone();
        }
    }
    tables[table_position] = with_rls_policies(&tables[table_position], policies);
    schemas[schema_position] = with_tables(&schemas[schema_position], tables);
    Ok(())
}

enum IndexApply<'a> {
    Append(&'a Index),
    Replace(&'a Index),
}

fn replace_index_on_parent(
    schemas: &mut [SchemaModel],
    schema_name: &ObjectName,
    parent_name: &ObjectName,
    apply: IndexApply<'_>,
) -> Result<(), ApplyIndexError> {
    let schema_position = schemas
        .iter()
        .position(|schema| schema.name() == schema_name)
        .ok_or_else(|| ApplyIndexError::SchemaNotFound {
            name: schema_name.as_str().to_string(),
        })?;
    if let Some(table_position) = schemas[schema_position]
        .tables()
        .iter()
        .position(|existing| existing.name() == parent_name)
    {
        let mut tables = schemas[schema_position].tables().to_vec();
        let mut indexes = tables[table_position].indexes().to_vec();
        apply_to_indexes(&mut indexes, apply)?;
        tables[table_position] = with_indexes(&tables[table_position], indexes);
        schemas[schema_position] = with_tables(&schemas[schema_position], tables);
        return Ok(());
    }
    let mut materialized_views = schemas[schema_position].materialized_views().to_vec();
    let view_position = materialized_views
        .iter()
        .position(|existing| existing.name() == parent_name)
        .ok_or_else(|| ApplyIndexError::ParentNotFound {
            schema: schema_name.as_str().to_string(),
            name: parent_name.as_str().to_string(),
        })?;
    let mut indexes = materialized_views[view_position].indexes().to_vec();
    apply_to_indexes(&mut indexes, apply)?;
    materialized_views[view_position] =
        with_matview_indexes(&materialized_views[view_position], indexes);
    schemas[schema_position] =
        with_materialized_views(&schemas[schema_position], materialized_views);
    Ok(())
}

fn apply_to_indexes(
    indexes: &mut Vec<Index>,
    apply: IndexApply<'_>,
) -> Result<(), ApplyIndexError> {
    match apply {
        IndexApply::Append(index) => indexes.push(index.clone()),
        IndexApply::Replace(index) => {
            let index_position = indexes
                .iter()
                .position(|existing| existing.id() == index.id())
                .ok_or_else(|| ApplyIndexError::IndexNotFound {
                    id: index.id().as_str().to_string(),
                })?;
            indexes[index_position] = index.clone();
        }
    }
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

fn view_schema_position(
    schemas: &[SchemaModel],
    name: &ObjectName,
) -> Result<usize, ApplyViewError> {
    schemas
        .iter()
        .position(|schema| schema.name() == name)
        .ok_or_else(|| ApplyViewError::SchemaNotFound {
            name: name.as_str().to_string(),
        })
}

fn matview_schema_position(
    schemas: &[SchemaModel],
    name: &ObjectName,
) -> Result<usize, ApplyMaterializedViewError> {
    schemas
        .iter()
        .position(|schema| schema.name() == name)
        .ok_or_else(|| ApplyMaterializedViewError::SchemaNotFound {
            name: name.as_str().to_string(),
        })
}

fn function_schema_position(
    schemas: &[SchemaModel],
    name: &ObjectName,
) -> Result<usize, ApplyFunctionError> {
    schemas
        .iter()
        .position(|schema| schema.name() == name)
        .ok_or_else(|| ApplyFunctionError::SchemaNotFound {
            name: name.as_str().to_string(),
        })
}

fn procedure_schema_position(
    schemas: &[SchemaModel],
    name: &ObjectName,
) -> Result<usize, ApplyProcedureError> {
    schemas
        .iter()
        .position(|schema| schema.name() == name)
        .ok_or_else(|| ApplyProcedureError::SchemaNotFound {
            name: name.as_str().to_string(),
        })
}

fn sequence_schema_position(
    schemas: &[SchemaModel],
    name: &ObjectName,
) -> Result<usize, ApplySequenceError> {
    schemas
        .iter()
        .position(|schema| schema.name() == name)
        .ok_or_else(|| ApplySequenceError::SchemaNotFound {
            name: name.as_str().to_string(),
        })
}

fn enum_schema_position(
    schemas: &[SchemaModel],
    name: &ObjectName,
) -> Result<usize, ApplyEnumError> {
    schemas
        .iter()
        .position(|schema| schema.name() == name)
        .ok_or_else(|| ApplyEnumError::SchemaNotFound {
            name: name.as_str().to_string(),
        })
}

fn domain_schema_position(
    schemas: &[SchemaModel],
    name: &ObjectName,
) -> Result<usize, ApplyDomainError> {
    schemas
        .iter()
        .position(|schema| schema.name() == name)
        .ok_or_else(|| ApplyDomainError::SchemaNotFound {
            name: name.as_str().to_string(),
        })
}

fn composite_schema_position(
    schemas: &[SchemaModel],
    name: &ObjectName,
) -> Result<usize, ApplyCompositeError> {
    schemas
        .iter()
        .position(|schema| schema.name() == name)
        .ok_or_else(|| ApplyCompositeError::SchemaNotFound {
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
    reconstruct_schema(
        schema,
        name,
        comment,
        schema.tables().to_vec(),
        schema.views().to_vec(),
        schema.materialized_views().to_vec(),
        schema.functions().to_vec(),
        schema.procedures().to_vec(),
    )
}

fn with_tables(schema: &SchemaModel, tables: Vec<Table>) -> SchemaModel {
    reconstruct_schema(
        schema,
        schema.name().clone(),
        schema.comment().map(str::to_string),
        tables,
        schema.views().to_vec(),
        schema.materialized_views().to_vec(),
        schema.functions().to_vec(),
        schema.procedures().to_vec(),
    )
}

fn with_views(schema: &SchemaModel, views: Vec<View>) -> SchemaModel {
    reconstruct_schema(
        schema,
        schema.name().clone(),
        schema.comment().map(str::to_string),
        schema.tables().to_vec(),
        views,
        schema.materialized_views().to_vec(),
        schema.functions().to_vec(),
        schema.procedures().to_vec(),
    )
}

fn with_materialized_views(
    schema: &SchemaModel,
    materialized_views: Vec<MaterializedView>,
) -> SchemaModel {
    reconstruct_schema(
        schema,
        schema.name().clone(),
        schema.comment().map(str::to_string),
        schema.tables().to_vec(),
        schema.views().to_vec(),
        materialized_views,
        schema.functions().to_vec(),
        schema.procedures().to_vec(),
    )
}

fn with_functions(schema: &SchemaModel, functions: Vec<Function>) -> SchemaModel {
    reconstruct_schema(
        schema,
        schema.name().clone(),
        schema.comment().map(str::to_string),
        schema.tables().to_vec(),
        schema.views().to_vec(),
        schema.materialized_views().to_vec(),
        functions,
        schema.procedures().to_vec(),
    )
}

fn with_procedures(schema: &SchemaModel, procedures: Vec<Procedure>) -> SchemaModel {
    reconstruct_schema(
        schema,
        schema.name().clone(),
        schema.comment().map(str::to_string),
        schema.tables().to_vec(),
        schema.views().to_vec(),
        schema.materialized_views().to_vec(),
        schema.functions().to_vec(),
        procedures,
    )
}

fn with_sequences(schema: &SchemaModel, sequences: Vec<Sequence>) -> SchemaModel {
    SchemaModel::new(
        schema.id().clone(),
        schema.name().clone(),
        schema.comment().map(str::to_string),
        sequences,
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

fn with_enum_types(schema: &SchemaModel, enum_types: Vec<EnumType>) -> SchemaModel {
    SchemaModel::new(
        schema.id().clone(),
        schema.name().clone(),
        schema.comment().map(str::to_string),
        schema.sequences().to_vec(),
        enum_types,
        schema.domain_types().to_vec(),
        schema.composite_types().to_vec(),
        schema.tables().to_vec(),
        schema.views().to_vec(),
        schema.materialized_views().to_vec(),
        schema.functions().to_vec(),
        schema.procedures().to_vec(),
    )
}

fn with_domain_types(schema: &SchemaModel, domain_types: Vec<DomainType>) -> SchemaModel {
    SchemaModel::new(
        schema.id().clone(),
        schema.name().clone(),
        schema.comment().map(str::to_string),
        schema.sequences().to_vec(),
        schema.enum_types().to_vec(),
        domain_types,
        schema.composite_types().to_vec(),
        schema.tables().to_vec(),
        schema.views().to_vec(),
        schema.materialized_views().to_vec(),
        schema.functions().to_vec(),
        schema.procedures().to_vec(),
    )
}

fn with_composite_types(schema: &SchemaModel, composite_types: Vec<CompositeType>) -> SchemaModel {
    SchemaModel::new(
        schema.id().clone(),
        schema.name().clone(),
        schema.comment().map(str::to_string),
        schema.sequences().to_vec(),
        schema.enum_types().to_vec(),
        schema.domain_types().to_vec(),
        composite_types,
        schema.tables().to_vec(),
        schema.views().to_vec(),
        schema.materialized_views().to_vec(),
        schema.functions().to_vec(),
        schema.procedures().to_vec(),
    )
}

// Flat record reconstruction — same policy as `SchemaModel::new`.
#[allow(clippy::too_many_arguments)] // mirrors SchemaModel::new's independent entity arrays
fn reconstruct_schema(
    schema: &SchemaModel,
    name: ObjectName,
    comment: Option<String>,
    tables: Vec<Table>,
    views: Vec<View>,
    materialized_views: Vec<MaterializedView>,
    functions: Vec<Function>,
    procedures: Vec<Procedure>,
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
        views,
        materialized_views,
        functions,
        procedures,
    )
}

fn with_columns(table: &Table, columns: Vec<Column>) -> Table {
    reconstruct_table(
        table,
        columns,
        table.constraints().to_vec(),
        table.indexes().to_vec(),
        table.triggers().to_vec(),
        table.rls_policies().to_vec(),
    )
}

fn with_constraints(table: &Table, constraints: Vec<Constraint>) -> Table {
    reconstruct_table(
        table,
        table.columns().to_vec(),
        constraints,
        table.indexes().to_vec(),
        table.triggers().to_vec(),
        table.rls_policies().to_vec(),
    )
}

fn with_indexes(table: &Table, indexes: Vec<Index>) -> Table {
    reconstruct_table(
        table,
        table.columns().to_vec(),
        table.constraints().to_vec(),
        indexes,
        table.triggers().to_vec(),
        table.rls_policies().to_vec(),
    )
}

fn with_triggers(table: &Table, triggers: Vec<Trigger>) -> Table {
    reconstruct_table(
        table,
        table.columns().to_vec(),
        table.constraints().to_vec(),
        table.indexes().to_vec(),
        triggers,
        table.rls_policies().to_vec(),
    )
}

fn with_rls_policies(table: &Table, rls_policies: Vec<RlsPolicy>) -> Table {
    reconstruct_table(
        table,
        table.columns().to_vec(),
        table.constraints().to_vec(),
        table.indexes().to_vec(),
        table.triggers().to_vec(),
        rls_policies,
    )
}

fn reconstruct_table(
    table: &Table,
    columns: Vec<Column>,
    constraints: Vec<Constraint>,
    indexes: Vec<Index>,
    triggers: Vec<Trigger>,
    rls_policies: Vec<RlsPolicy>,
) -> Table {
    Table::new(
        table.id().clone(),
        table.name().clone(),
        table.comment().map(str::to_string),
        table.unlogged(),
        columns,
        constraints,
        indexes,
        triggers,
        table.row_security(),
        rls_policies,
        table.partitioning().cloned(),
        table.partition_membership().cloned(),
    )
}

fn with_matview_indexes(view: &MaterializedView, indexes: Vec<Index>) -> MaterializedView {
    MaterializedView::new(
        view.id().clone(),
        view.name().clone(),
        view.columns().to_vec(),
        view.definition().clone(),
        view.dependencies().to_vec(),
        view.populated(),
        indexes,
        view.comment().map(str::to_string),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_rename_rejects_attached_trigger_function_row_references_atomically() {
        let table = table_with_triggers(
            "table",
            "orders",
            vec![simple_column("column", "id")],
            vec![simple_trigger("trigger", "audit")],
        );
        for (body, accepted) in [
            ("BEGIN NEW.id := OLD.id + 1; RETURN NEW; END", false),
            ("BEGIN RETURN NEW; END", true),
            ("BEGIN RAISE NOTICE 'id'; RETURN NEW; END", true),
        ] {
            let original = vec![
                schema_with_table("sales", "sales", table.clone()),
                schema_with_function(
                    "audit",
                    "audit",
                    simple_function("function", "log_change", &[], body),
                ),
            ];
            let mut service = super::super::EditOperationService::new(original.clone(), vec![]);
            let result = service.apply(&column_update(
                "id",
                "sales",
                "orders",
                simple_column("column", "renamed"),
            ));
            assert_eq!(result.is_ok(), accepted, "{body}: {result:?}");
            if !accepted {
                let crate::editing::CommitError::Invalid(report) = result.unwrap_err() else {
                    panic!("expected field diagnostic")
                };
                assert_eq!(
                    report.diagnostics()[0].kind(),
                    &crate::editing::DiagnosticKind::UnsupportedRename {
                        entity: "function".into(),
                        field: "sourceCode".into(),
                    }
                );
                assert_eq!(service.schemas(), original);
                assert!(!service.can_undo());
            }
        }
    }

    #[test]
    fn schema_rename_rejects_cast_regclass_default_without_mutation_or_history() {
        let column = Column::new(
            id("column"),
            name("id"),
            data_type("integer"),
            None,
            false,
            ColumnGenerationRule::DefaultExpression(
                "nextval(CAST('sales.seq' AS regclass))".into(),
            ),
            None,
        );
        let original = vec![with_sequences(
            &schema_with_table(
                "sales",
                "sales",
                simple_table("table", "orders", vec![column]),
            ),
            vec![simple_sequence("sequence", "seq", None)],
        )];
        let mut service = super::super::EditOperationService::new(original.clone(), vec![]);
        let error = service
            .apply(&EditOperation::Update {
                target: EntityRef::for_schema(name("sales")),
                draft: EntityDraft::Schema(SchemaDraft::new(id("sales"), name("renamed"), None)),
            })
            .unwrap_err();
        let crate::editing::CommitError::Invalid(report) = error else {
            panic!("expected field diagnostic")
        };
        assert_eq!(
            report.diagnostics()[0].kind(),
            &crate::editing::DiagnosticKind::UnsupportedRename {
                entity: "column".into(),
                field: "defaultExpression".into(),
            }
        );
        assert_eq!(service.schemas(), original);
        assert!(!service.can_undo());
    }

    #[test]
    fn column_rename_validates_added_removed_and_replaced_candidate_sql_atomically() {
        let column = |column_name: &str, expression: Option<&str>| {
            Column::new(
                id("column"),
                name(column_name),
                data_type("integer"),
                None,
                true,
                expression.map_or(ColumnGenerationRule::None, |sql| {
                    ColumnGenerationRule::DefaultExpression(sql.into())
                }),
                None,
            )
        };
        for (old, new, accepted) in [
            (None, Some("id + 1"), false),
            (Some("id + 1"), None, true),
            (Some("id + 1"), Some("42"), true),
        ] {
            let original = vec![schema_with_table(
                "sales",
                "sales",
                simple_table("table", "orders", vec![column("id", old)]),
            )];
            let mut schemas = original.clone();
            let result = apply_column(
                &mut schemas,
                &column_update("id", "sales", "orders", column("renamed", new)),
            );
            assert_eq!(result.is_ok(), accepted, "{old:?} -> {new:?}: {result:?}");
            if !accepted {
                assert_eq!(schemas, original);
            }
        }
    }

    #[test]
    fn schema_rename_checks_materialized_view_index_sql() {
        let index = Index::new(
            id("index"),
            name("index"),
            false,
            btree(),
            vec![index_column("id")],
            vec![],
            false,
            Some("sales.helper() > 0".into()),
        );
        let view = MaterializedView::new(
            id("view"),
            name("view"),
            vec![],
            Definition::new("SELECT 1").unwrap(),
            vec![],
            true,
            vec![index],
            None,
        );
        let schema = with_functions(
            &schema_with_table_and_matview(
                "sales",
                "sales",
                simple_table("table", "orders", vec![]),
                view,
            ),
            vec![simple_function("helper", "helper", &[], "SELECT 1")],
        );
        let schemas = vec![schema];
        let rename = super::super::rename::Rename::schema(&schemas[0], &name("renamed"));
        assert_eq!(
            rename.unsupported(&schemas),
            Some(("index".into(), "predicate".into()))
        );
    }

    #[test]
    fn schema_rename_checks_routine_argument_defaults() {
        let arguments = vec![Argument::new(
            None,
            data_type("integer"),
            ArgumentMode::In,
            Some("sales.helper()".into()),
        )];
        let function = Function::new(
            id("function"),
            name("function"),
            arguments.clone(),
            data_type("integer"),
            false,
            Language::new("sql").unwrap(),
            Volatility::Immutable,
            RoutineSecurity::Invoker,
            vec![],
            true,
            ParallelSafety::Safe,
            false,
            100.0,
            0.0,
            SourceCode::new("SELECT 1").unwrap(),
            None,
        );
        let procedure = Procedure::new(
            id("procedure"),
            name("procedure"),
            arguments,
            Language::new("sql").unwrap(),
            RoutineSecurity::Invoker,
            vec![],
            SourceCode::new("SELECT 1").unwrap(),
            None,
        );
        let base = schema_with_function(
            "sales",
            "sales",
            simple_function("helper", "helper", &[], "SELECT 1"),
        );
        for (schema, entity) in [
            (
                with_functions(&base, vec![base.functions()[0].clone(), function]),
                "function",
            ),
            (with_procedures(&base, vec![procedure]), "procedure"),
        ] {
            let rename = super::super::rename::Rename::schema(&schema, &name("renamed"));
            assert_eq!(
                rename.unsupported(&[schema]),
                Some((entity.into(), "arguments[0].defaultExpression".into()))
            );
        }
    }

    #[test]
    fn rename_rejects_each_affected_column_sql_field_with_precise_diagnostic() {
        let original = simple_table("table", "orders", vec![simple_column("column", "id")]);
        let check = with_constraints(
            &original,
            vec![Constraint::new(
                id("check"),
                name("check"),
                ConstraintKind::Check(CheckConstraintDetails::new("id > 0", false, false).unwrap()),
            )],
        );
        let index = with_indexes(
            &original,
            vec![Index::new(
                id("index"),
                name("index"),
                false,
                btree(),
                vec![index_column("id")],
                vec![],
                false,
                Some("id > 0".into()),
            )],
        );
        let trigger = with_triggers(
            &original,
            vec![Trigger::new(
                id("trigger"),
                name("trigger"),
                TriggerTiming::After,
                vec![TriggerEvent::Update],
                TriggerLevel::Row,
                Reference::new("outside.fn", true).unwrap(),
                vec![],
                None,
                Some("OLD.id > 0".into()),
                None,
                None,
                true,
                None,
                None,
            )],
        );
        let policy = with_rls_policies(
            &original,
            vec![RlsPolicy::new(
                id("policy"),
                name("policy"),
                true,
                PolicyCommand::All,
                vec!["public".into()],
                Some("id > 0".into()),
                None,
                None,
            )],
        );
        for (table, entity, field) in [
            (check, "check", "expression"),
            (index, "index", "predicate"),
            (trigger, "trigger", "whenExpression"),
            (policy, "policy", "usingExpression"),
        ] {
            let schemas = vec![schema_with_table("sales", "sales", table)];
            let mut service = crate::editing::EditOperationService::new(schemas.clone(), vec![]);
            let error = service
                .apply(&column_update(
                    "id",
                    "sales",
                    "orders",
                    simple_column("column", "renamed"),
                ))
                .unwrap_err();
            let crate::editing::CommitError::Invalid(report) = error else {
                panic!("expected field diagnostic")
            };
            assert_eq!(report.diagnostics()[0].field(), Some("name"));
            assert_eq!(
                report.diagnostics()[0].kind(),
                &crate::editing::DiagnosticKind::UnsupportedRename {
                    entity: entity.into(),
                    field: field.into()
                }
            );
            assert_eq!(service.schemas(), schemas);
            assert!(!service.can_undo());
            assert!(!service.can_redo());
        }
    }

    #[test]
    fn schema_rename_rejects_modeled_types_in_domain_composite_and_routine_arguments() {
        let base = schema_with_table("sales", "sales", simple_table("table", "orders", vec![]));
        let domain = DomainType::new(
            id("domain"),
            name("domain"),
            data_type("sales.status[]"),
            None,
            false,
            None,
            vec![],
            None,
        );
        let composite = CompositeType::new(
            id("composite"),
            name("composite"),
            vec![CompositeAttribute::new(
                name("value"),
                data_type("sales.status"),
                None,
                None,
            )],
            None,
        );
        let function = simple_function("function", "function", &["sales.status[]"], "SELECT 1");
        let procedure = simple_procedure("procedure", "procedure", &["sales.status"], "SELECT 1");
        for (schema, entity, field) in [
            (with_domain_types(&base, vec![domain]), "domain", "baseType"),
            (
                with_composite_types(&base, vec![composite]),
                "composite",
                "attributes[0].dataType",
            ),
            (
                with_functions(&base, vec![function]),
                "function",
                "arguments[0].dataType",
            ),
            (
                with_procedures(&base, vec![procedure]),
                "procedure",
                "arguments[0].dataType",
            ),
        ] {
            let schemas = vec![schema];
            let mut direct = schemas.clone();
            let op = EditOperation::Update {
                target: EntityRef::for_schema(name("sales")),
                draft: EntityDraft::Schema(SchemaDraft::new(id("sales"), name("renamed"), None)),
            };
            assert_eq!(
                apply_schema(&mut direct, &op),
                Err(ApplySchemaError::UnsupportedRename {
                    entity: entity.into(),
                    field: field.into()
                })
            );
            assert_eq!(direct, schemas);
        }
    }

    #[test]
    fn rename_rejects_dependent_view_sql_without_mutation_or_history() {
        let parent = simple_table("parent", "orders", vec![simple_column("col", "id")]);
        let view = View::new(
            id("view"),
            name("view"),
            vec![],
            Definition::new("SELECT id FROM sales.orders").unwrap(),
            vec![Reference::new("sales.orders", false).unwrap()],
            None,
            false,
            false,
            None,
        );
        let schemas = vec![with_views(
            &schema_with_table("sales", "sales", parent),
            vec![view],
        )];
        let mut service = crate::editing::EditOperationService::new(schemas.clone(), vec![]);
        let result = service.apply(&table_update(
            "orders",
            "sales",
            simple_table("parent", "renamed", vec![simple_column("col", "id")]),
        ));
        assert!(
            result.is_err(),
            "dependent view SQL cannot be rewritten safely"
        );
        assert_eq!(service.schemas(), schemas);
        assert!(!service.can_undo());
    }

    #[test]
    fn rename_rejects_column_expression_without_mutation_or_history() {
        let table = table_with_indexes(
            "parent",
            "orders",
            vec![simple_column("col", "id")],
            vec![Index::new(
                id("idx"),
                name("idx"),
                false,
                btree(),
                vec![IndexColumn::new(
                    ColumnOrExpression::Expression("abs(id)".into()),
                    None,
                    None,
                    None,
                    None,
                )],
                vec![],
                false,
                None,
            )],
        );
        let schemas = vec![schema_with_table("sales", "sales", table)];
        let mut service = crate::editing::EditOperationService::new(schemas.clone(), vec![]);
        assert!(
            service
                .apply(&column_update(
                    "id",
                    "sales",
                    "orders",
                    simple_column("col", "renamed")
                ))
                .is_err()
        );
        assert_eq!(service.schemas(), schemas);
        assert!(!service.can_undo());
    }

    #[test]
    fn rename_retargets_modeled_qualified_type_naming_the_renamed_schema() {
        // `schema_with_table` seeds an `EnumType` named "status" in this
        // same schema (its own doc/fixture below) — "sales.status[]" is a
        // genuine, valid reference to it, exactly the reverse-engineered
        // "enum-typed column in the renamed schema" case the regression
        // covers (R2): a qualified `dataType` is structured enough to
        // retarget, not a reason to refuse the whole rename.
        let column = Column::new(
            id("col"),
            name("status"),
            data_type("sales.status[]"),
            None,
            false,
            ColumnGenerationRule::None,
            None,
        );
        let schemas = vec![schema_with_table(
            "sales",
            "sales",
            simple_table("parent", "orders", vec![column]),
        )];
        let mut service = crate::editing::EditOperationService::new(schemas.clone(), vec![]);
        service
            .apply(&EditOperation::Update {
                target: EntityRef::for_schema(name("sales")),
                draft: EntityDraft::Schema(SchemaDraft::new(id("sales"), name("renamed"), None)),
            })
            .expect("a qualified dataType naming the renamed schema must retarget, not refuse");
        let renamed_schemas = service.schemas().to_vec();
        assert_eq!(
            renamed_schemas[0].tables()[0].columns()[0]
                .data_type()
                .as_str(),
            "renamed.status[]",
            "the schema segment retargets; the type name and array suffix are preserved verbatim"
        );
        assert!(service.undo());
        assert_eq!(service.schemas(), schemas);
        assert!(service.redo());
        assert_eq!(service.schemas(), renamed_schemas);
    }

    #[test]
    fn schema_rename_refuses_composing_a_data_type_the_new_schema_would_need_quoting_for() {
        // Driven by the independent closeout: `b285d8d` traded this
        // precise refusal for silently writing an unquoted `dataType` no
        // `format_type()` call would ever produce. A new schema name
        // `format_type()` itself would quote — an uppercase letter, an
        // embedded space, or a reserved word — must still refuse the
        // rename rather than compose one.
        for new_schema in ["Warehouse", "ware house", "select"] {
            let column = Column::new(
                id("col"),
                name("status"),
                data_type("sales.status[]"),
                None,
                false,
                ColumnGenerationRule::None,
                None,
            );
            let schemas = vec![schema_with_table(
                "sales",
                "sales",
                simple_table("parent", "orders", vec![column]),
            )];
            let mut service = crate::editing::EditOperationService::new(schemas.clone(), vec![]);
            let error = service
                .apply(&EditOperation::Update {
                    target: EntityRef::for_schema(name("sales")),
                    draft: EntityDraft::Schema(SchemaDraft::new(
                        id("sales"),
                        name(new_schema),
                        None,
                    )),
                })
                .unwrap_err();
            let crate::editing::CommitError::Invalid(report) = error else {
                panic!("expected field diagnostic for new schema {new_schema:?}")
            };
            assert_eq!(
                report.diagnostics()[0].kind(),
                &crate::editing::DiagnosticKind::UnsupportedRename {
                    entity: "col".into(),
                    field: "dataType".into(),
                },
                "new schema {new_schema:?}"
            );
            assert_eq!(service.schemas(), schemas, "new schema {new_schema:?}");
            assert!(!service.can_undo(), "new schema {new_schema:?}");
        }
    }

    #[test]
    fn schema_rename_retargets_view_output_column_typed_with_its_own_schema_type() {
        // R2 covered table columns only (previous test): a view's own
        // output-column `dataType` comes from the identical
        // `pg_catalog.format_type()` call adapter-pg's view and table
        // introspection both use, so it was still refused outright —
        // the very symptom R2 was raised to remove, still present for
        // views. Also proves the retargeted value round-trips through
        // the real writer and `crate::project::semantic` reader.
        let view = View::new(
            id("view"),
            name("vw_status"),
            vec![ViewColumn::new(
                name("status"),
                data_type("sales.status"),
                None,
            )],
            Definition::new("SELECT 'open' AS status").unwrap(),
            Vec::new(),
            None,
            false,
            false,
            None,
        );
        let schemas = vec![SchemaModel::new(
            id("sales"),
            name("sales"),
            None,
            Vec::new(),
            vec![EnumType::new(
                id("enum_status"),
                name("status"),
                vec!["open".into(), "closed".into()],
                None,
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![view],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        let mut service = crate::editing::EditOperationService::new(schemas.clone(), vec![]);
        service
            .apply(&EditOperation::Update {
                target: EntityRef::for_schema(name("sales")),
                draft: EntityDraft::Schema(SchemaDraft::new(id("sales"), name("renamed"), None)),
            })
            .expect(
                "a view output column typed with its own schema's enum must retarget, not refuse",
            );
        let renamed_schemas = service.schemas().to_vec();
        assert_eq!(
            renamed_schemas[0].views()[0].columns()[0]
                .data_type()
                .as_str(),
            "renamed.status",
        );

        let layout = crate::layout::LayoutSnapshot::new();
        let file_set = crate::project::write_project(&crate::project::ProjectWriteInput::new(
            &renamed_schemas,
            &[],
            &layout,
        ))
        .expect("write_project must accept the retargeted model");
        let manifest: serde_json::Value = serde_json::from_str(file_set.manifest()).unwrap();
        let layout_value: serde_json::Value = serde_json::from_str(file_set.layout()).unwrap();
        let schema_files: std::collections::HashMap<String, serde_json::Value> = file_set
            .schemas()
            .iter()
            .map(|f| {
                (
                    f.path().to_string(),
                    serde_json::from_str(f.contents()).unwrap(),
                )
            })
            .collect();
        let loaded = crate::project::load_project(manifest, &schema_files, layout_value)
            .expect("the retargeted dataType must round-trip through save/load");
        assert_eq!(
            loaded.schemas()[0].views()[0].columns()[0]
                .data_type()
                .as_str(),
            "renamed.status",
        );
    }

    #[test]
    fn rename_column_updates_cross_schema_fk_columns_but_preserves_external_targets() {
        let parent = simple_table("parent", "orders", vec![simple_column("col_parent", "id")]);
        let incoming = table_named_with_fk("incoming", "incoming", "sales.orders");
        let mut external_kind = incoming.constraints()[0].kind().clone();
        if let ConstraintKind::ForeignKey {
            referenced_table, ..
        } = &mut external_kind
        {
            *referenced_table = referenced_table.with_external(true);
        }
        let external = with_constraints(
            &simple_table(
                "external",
                "external",
                vec![simple_column("external_col", "id")],
            ),
            vec![Constraint::new(
                id("external_fk"),
                name("external_fk"),
                external_kind,
            )],
        );
        let mut schemas = vec![
            schema_with_table("sales", "sales", parent),
            with_tables(
                &empty_schema_model("other", "other", None),
                vec![incoming, external.clone()],
            ),
        ];
        apply_column(
            &mut schemas,
            &column_update("id", "sales", "orders", simple_column("col_parent", "key")),
        )
        .unwrap();
        let ConstraintKind::ForeignKey {
            columns,
            referenced_columns,
            ..
        } = schemas[1].tables()[0].constraints()[0].kind()
        else {
            panic!("expected FK")
        };
        assert_eq!(columns, &["id"]);
        assert_eq!(referenced_columns, &["key"]);
        assert_eq!(schemas[1].tables()[1], external);
    }

    #[test]
    fn rename_partition_preserves_child_partition_parent() {
        let root = simple_table("root", "root", vec![]);
        let partition = simple_partition("partition", "partition", "sales.root");
        let child = simple_partition("child", "child", "sales.partition");
        let mut schemas = vec![with_tables(
            &empty_schema_model("sch", "sales", None),
            vec![root, partition, child],
        )];
        apply_partition(
            &mut schemas,
            &partition_update(
                "partition",
                "sales",
                "root",
                simple_partition("partition", "renamed", "sales.root"),
            ),
        )
        .unwrap();
        assert_eq!(
            schemas[0].tables()[2]
                .partition_of()
                .unwrap()
                .qualified_name(),
            "sales.renamed"
        );
    }

    #[test]
    fn rename_table_updates_cross_schema_structured_references_only() {
        let parent = simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]);
        let trigger = Trigger::new(
            id("trg"),
            name("trg"),
            TriggerTiming::After,
            vec![TriggerEvent::Update],
            TriggerLevel::Row,
            Reference::new("sales.orders", false).unwrap(),
            vec!["sales.orders".into()],
            None,
            None,
            None,
            None,
            true,
            Some(crate::model::ConstraintTriggerDetails::new(
                Deferrability::NotDeferrable,
                Some(Reference::new("sales.orders", false).unwrap()),
            )),
            None,
        );
        let child = with_triggers(
            &with_columns(
                &simple_partition("tbl_child", "child", "sales.orders"),
                vec![simple_column("col_child", "id")],
            ),
            vec![trigger],
        );
        let foreign = with_tables(
            &empty_schema_model("sch_other", "other", None),
            vec![
                with_columns(
                    &table_named_with_fk("tbl_incoming", "incoming", "sales.orders"),
                    vec![simple_column("col_incoming", "id")],
                ),
                child,
            ],
        );
        let foreign = with_sequences(
            &foreign,
            vec![simple_sequence("seq", "seq", Some("sales.orders.id"))],
        );
        let schemas = vec![
            with_functions(
                &schema_with_table("sch_sales", "sales", parent),
                vec![simple_function("fn_orders", "orders", &[], "SELECT 1")],
            ),
            foreign,
        ];
        let mut service = crate::editing::EditOperationService::new(schemas.clone(), vec![]);
        service
            .apply(&table_update(
                "orders",
                "sales",
                simple_table(
                    "tbl_orders",
                    "purchases",
                    vec![simple_column("col_id", "id")],
                ),
            ))
            .unwrap();
        let other = &service.schemas()[1];
        let ConstraintKind::ForeignKey {
            referenced_table, ..
        } = other.tables()[0].constraints()[0].kind()
        else {
            panic!("expected FK")
        };
        assert_eq!(referenced_table.qualified_name(), "sales.purchases");
        assert_eq!(
            other.tables()[1].partition_of().unwrap().qualified_name(),
            "sales.purchases"
        );
        assert_eq!(
            other.tables()[1].triggers()[0]
                .constraint_table()
                .unwrap()
                .qualified_name(),
            "sales.purchases"
        );
        assert_eq!(
            other.tables()[1].triggers()[0].function().qualified_name(),
            "sales.orders"
        );
        assert_eq!(
            other.sequences()[0].owned_by().unwrap().qualified_name(),
            "sales.purchases.id"
        );
        let changed = service.schemas().to_vec();
        assert!(service.undo());
        assert_eq!(service.schemas(), schemas);
        assert!(service.redo());
        assert_eq!(service.schemas(), changed);
        service
            .apply(&EditOperation::Update {
                target: EntityRef::for_schema(name("sales")),
                draft: EntityDraft::Schema(SchemaDraft::new(
                    id("sch_sales"),
                    name("warehouse"),
                    None,
                )),
            })
            .unwrap();
        let other = &service.schemas()[1];
        assert_eq!(
            other.tables()[1].partition_of().unwrap().qualified_name(),
            "warehouse.purchases"
        );
        assert_eq!(
            other.tables()[1].triggers()[0].function().qualified_name(),
            "warehouse.orders"
        );
        assert_eq!(
            other.tables()[1].triggers()[0]
                .constraint_table()
                .unwrap()
                .qualified_name(),
            "warehouse.purchases"
        );
        assert_eq!(
            other.sequences()[0].owned_by().unwrap().qualified_name(),
            "warehouse.purchases.id"
        );
        assert!(service.undo());
        assert_eq!(service.schemas(), changed);
    }

    #[test]
    fn rename_column_preserves_constraints_indexes_triggers_partition_key_and_sequence() {
        let table = table_with_fk_to("sales.orders");
        let mut constraints = table.constraints().to_vec();
        constraints.push(primary_key("pk", "pk", &["id"]));
        constraints.push(unique_key("uq", "uq", &["id"]));
        constraints.push(Constraint::new(
            id("ex"),
            name("ex"),
            ConstraintKind::Exclusion {
                using: btree(),
                elements: vec![ExclusionElement::new(
                    ColumnOrExpression::Column("id".into()),
                    None,
                    None,
                    None,
                    None,
                    "=",
                )],
                predicate: None,
                include: vec!["id".into()],
                deferrability: Deferrability::NotDeferrable,
            },
        ));
        let trigger = Trigger::new(
            id("trg"),
            name("trg"),
            TriggerTiming::After,
            vec![TriggerEvent::Update],
            TriggerLevel::Row,
            Reference::new("external.fn", true).unwrap(),
            vec![],
            Some(vec!["id".into()]),
            None,
            None,
            None,
            true,
            None,
            None,
        );
        let table = Table::new(
            table.id().clone(),
            table.name().clone(),
            None,
            false,
            table.columns().to_vec(),
            constraints,
            vec![btree_index("idx", "idx", "id")],
            vec![trigger],
            table.row_security(),
            vec![],
            Some(crate::model::Partitioning::new(
                crate::model::PartitionStrategy::Range,
                vec!["id".into()],
            )),
            None,
        );
        let mut schemas = vec![with_sequences(
            &schema_with_table("sch_sales", "sales", table),
            vec![simple_sequence("seq", "seq", Some("sales.orders.id"))],
        )];
        apply_column(
            &mut schemas,
            &column_update("id", "sales", "orders", simple_column("col_id", "key")),
        )
        .unwrap();
        let table = &schemas[0].tables()[0];
        for constraint in &table.constraints()[1..3] {
            let (ConstraintKind::PrimaryKey { columns, .. }
            | ConstraintKind::Unique { columns, .. }) = constraint.kind()
            else {
                panic!("expected key")
            };
            assert_eq!(columns, &["key"]);
        }
        let ConstraintKind::Exclusion {
            elements, include, ..
        } = table.constraints()[3].kind()
        else {
            panic!("expected exclusion")
        };
        assert_eq!(elements[0].target().column(), Some("key"));
        assert_eq!(include, &["key"]);
        assert_eq!(
            table.indexes()[0].columns()[0].target().column(),
            Some("key")
        );
        assert_eq!(table.triggers()[0].columns().unwrap(), &["key"]);
        assert_eq!(table.partition_key().unwrap(), &["key"]);
        assert_eq!(
            schemas[0].sequences()[0]
                .owned_by()
                .unwrap()
                .qualified_name(),
            "sales.orders.key"
        );
        assert_eq!(table.columns()[0].id().as_str(), "col_id");
    }

    #[test]
    fn rename_schema_preserves_extension_install_schema_and_undo_redo() {
        let schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let extensions = vec![Extension::new(
            id("ext_a"),
            name("a"),
            ExtensionVersion::new("1").unwrap(),
            true,
            Reference::new("sales", false).unwrap(),
            None,
        )];
        let mut service =
            crate::editing::EditOperationService::new(schemas.clone(), extensions.clone());
        service
            .apply(&EditOperation::Update {
                target: EntityRef::for_schema(name("sales")),
                draft: EntityDraft::Schema(SchemaDraft::new(
                    id("sch_sales"),
                    name("renamed"),
                    None,
                )),
            })
            .unwrap();
        assert_eq!(
            service.extensions()[0].install_schema().qualified_name(),
            "renamed"
        );
        let renamed_schemas = service.schemas().to_vec();
        let renamed_extensions = service.extensions().to_vec();
        assert!(service.undo());
        assert_eq!(service.schemas(), schemas);
        assert_eq!(service.extensions(), extensions);
        assert!(service.redo());
        assert_eq!(service.schemas(), renamed_schemas);
        assert_eq!(service.extensions(), renamed_extensions);
    }

    #[test]
    fn rename_schema_preserves_incoming_foreign_key_reference() {
        let original = schema_with_table("sch_sales", "sales", table_with_fk_to("sales.orders"));
        let mut schemas = vec![original];
        apply_schema(
            &mut schemas,
            &EditOperation::Update {
                target: EntityRef::for_schema(name("sales")),
                draft: EntityDraft::Schema(SchemaDraft::new(
                    id("sch_sales"),
                    name("renamed"),
                    None,
                )),
            },
        )
        .unwrap();
        let ConstraintKind::ForeignKey {
            referenced_table, ..
        } = schemas[0].tables()[0].constraints()[0].kind()
        else {
            panic!("expected FK")
        };
        assert_eq!(referenced_table.qualified_name(), "renamed.orders");
    }

    #[test]
    fn rename_table_preserves_incoming_foreign_key_reference() {
        let table = table_with_fk_to("sales.orders");
        let mut schemas = vec![schema_with_table("sch_sales", "sales", table.clone())];
        let renamed = Table::new(
            table.id().clone(),
            name("purchases"),
            None,
            false,
            table.columns().to_vec(),
            table.constraints().to_vec(),
            vec![],
            vec![],
            table.row_security(),
            vec![],
            None,
            None,
        );
        apply_table(&mut schemas, &table_update("orders", "sales", renamed)).unwrap();
        let ConstraintKind::ForeignKey {
            referenced_table, ..
        } = schemas[0].tables()[0].constraints()[0].kind()
        else {
            panic!("expected FK")
        };
        assert_eq!(referenced_table.qualified_name(), "sales.purchases");
    }

    #[test]
    fn rename_column_preserves_both_sides_of_self_foreign_key() {
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_fk_to("sales.orders"),
        )];
        apply_column(
            &mut schemas,
            &column_update("id", "sales", "orders", simple_column("col_id", "key")),
        )
        .unwrap();
        let ConstraintKind::ForeignKey {
            columns,
            referenced_columns,
            ..
        } = schemas[0].tables()[0].constraints()[0].kind()
        else {
            panic!("expected FK")
        };
        assert_eq!(columns, &["key"]);
        assert_eq!(referenced_columns, &["key"]);
    }

    #[test]
    fn rename_column_refuses_when_a_dependent_view_reads_it() {
        let table = simple_table(
            "tbl_orders",
            "orders",
            vec![simple_column("col_notes", "notes")],
        );
        let view = View::new(
            id("view_notes"),
            name("notes_view"),
            vec![ViewColumn::new(name("notes"), data_type("text"), None)],
            Definition::new("SELECT notes FROM sales.orders").unwrap(),
            vec![Reference::new("sales.orders", false).unwrap()],
            None,
            false,
            false,
            None,
        );
        let mut schemas = vec![with_views(
            &schema_with_table("sch_sales", "sales", table),
            vec![view],
        )];
        let err = apply_column(
            &mut schemas,
            &column_update(
                "notes",
                "sales",
                "orders",
                simple_column("col_notes", "comment"),
            ),
        )
        .unwrap_err();
        assert_eq!(
            err,
            ApplyTableColumnError::UnsupportedRename {
                entity: "view_notes".into(),
                field: "definition".into(),
            }
        );
    }

    /// The F4 reproduction: a view structurally depends on the table
    /// (`dependencies()` references it) but its body and derived output
    /// columns never mention the renamed column, so the rename must
    /// proceed — a table-granular refusal keyed only on "this table has
    /// some dependent view" would wrongly block this.
    #[test]
    fn rename_column_succeeds_when_a_dependent_view_does_not_read_it() {
        let table = simple_table(
            "tbl_orders",
            "orders",
            vec![simple_column("col_notes", "notes")],
        );
        let view = View::new(
            id("view_notes"),
            name("notes_view"),
            vec![ViewColumn::new(name("literal"), data_type("integer"), None)],
            Definition::new("SELECT 1").unwrap(),
            vec![Reference::new("sales.orders", false).unwrap()],
            None,
            false,
            false,
            None,
        );
        let mut schemas = vec![with_views(
            &schema_with_table("sch_sales", "sales", table),
            vec![view],
        )];
        apply_column(
            &mut schemas,
            &column_update(
                "notes",
                "sales",
                "orders",
                simple_column("col_notes", "comment"),
            ),
        )
        .unwrap();
        assert_eq!(
            schemas[0].tables()[0].columns()[0].name().as_str(),
            "comment"
        );
    }

    /// A `SELECT *` (or an unaliased direct selection) leaves the
    /// view's stored `columns[].name` mirroring the base column's
    /// pre-rename name, even though nothing in `definition()`'s raw SQL
    /// text literally names it. Letting this rename through would
    /// silently desynchronize `columns[].name` from the real query.
    #[test]
    fn rename_column_refuses_when_a_dependent_view_output_column_mirrors_the_old_name() {
        let table = simple_table(
            "tbl_orders",
            "orders",
            vec![simple_column("col_notes", "notes")],
        );
        let view = View::new(
            id("view_notes"),
            name("notes_view"),
            vec![ViewColumn::new(name("notes"), data_type("text"), None)],
            Definition::new("SELECT * FROM sales.orders").unwrap(),
            vec![Reference::new("sales.orders", false).unwrap()],
            None,
            false,
            false,
            None,
        );
        let mut schemas = vec![with_views(
            &schema_with_table("sch_sales", "sales", table),
            vec![view],
        )];
        let err = apply_column(
            &mut schemas,
            &column_update(
                "notes",
                "sales",
                "orders",
                simple_column("col_notes", "comment"),
            ),
        )
        .unwrap_err();
        assert_eq!(
            err,
            ApplyTableColumnError::UnsupportedRename {
                entity: "view_notes".into(),
                field: "columns[0].name".into(),
            }
        );
    }
    use crate::editing::EntityRef;
    use crate::model::{
        AccessMethod, Argument, ArgumentMode, CheckConstraintDetails, Column, ColumnGenerationRule,
        ColumnOrExpression, CompositeAttribute, CompositeType, Constraint, ConstraintKind,
        DataType, Deferrability, Definition, DeleteAction, DomainCheckConstraint, DomainType,
        EntityId, EnumType, ExclusionElement, Extension, ExtensionVersion, Function, Index,
        IndexColumn, Language, MatchType, MaterializedView, OperatorClass, ParallelSafety,
        PartitionMembership, PolicyCommand, Procedure, Reference, ReferentialAction, RlsPolicy,
        RoutineSecurity, RowSecurity, Sequence, SourceCode, Table, Trigger, TriggerEvent,
        TriggerLevel, TriggerTiming, View, ViewColumn, Volatility,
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
    fn update_preserves_entity_arrays_and_unresolved_qualified_names() {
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
    fn update_table_preserves_sibling_identity_and_rewrites_its_foreign_key() {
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
        assert_eq!(schemas[0].tables()[1].id(), invoices.id());
        assert_eq!(schemas[0].tables()[1].columns(), invoices.columns());
        match schemas[0].tables()[1].constraints()[0].kind() {
            ConstraintKind::ForeignKey {
                referenced_table, ..
            } => assert_eq!(referenced_table.qualified_name(), "sales.purchases"),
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

    fn btree() -> AccessMethod {
        AccessMethod::new("btree").unwrap()
    }

    fn index_column(column: &str) -> IndexColumn {
        IndexColumn::new(
            ColumnOrExpression::Column(column.to_string()),
            None,
            None,
            None,
            None,
        )
    }

    fn btree_index(index_id: &str, index_name: &str, column: &str) -> Index {
        Index::new(
            id(index_id),
            name(index_name),
            false,
            btree(),
            vec![index_column(column)],
            Vec::new(),
            false,
            None,
        )
    }

    fn rich_index() -> Index {
        let mut parameters = std::collections::BTreeMap::new();
        parameters.insert("siglen".to_string(), "32".to_string());
        Index::new(
            id("idx_rich"),
            name("orders_email_lower_idx"),
            false,
            btree(),
            vec![IndexColumn::new(
                ColumnOrExpression::Expression("lower(email)".to_string()),
                Some(OperatorClass::new("text_pattern_ops", parameters)),
                None,
                None,
                None,
            )],
            vec!["id".into(), "code".into()],
            false,
            Some("active".into()),
        )
    }

    fn table_with_indexes(
        table_id: &str,
        table_name: &str,
        columns: Vec<Column>,
        indexes: Vec<Index>,
    ) -> Table {
        Table::new(
            id(table_id),
            name(table_name),
            Some("kept".into()),
            false,
            columns,
            vec![primary_key("con_pk", "orders_pkey", &["id"])],
            indexes,
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn simple_matview(view_id: &str, view_name: &str, indexes: Vec<Index>) -> MaterializedView {
        MaterializedView::new(
            id(view_id),
            name(view_name),
            vec![ViewColumn::new(name("total"), data_type("bigint"), None)],
            Definition::new("SELECT count(*) AS total FROM sales.orders").unwrap(),
            vec![Reference::new("sales.orders", false).unwrap()],
            true,
            indexes,
            Some("kept".into()),
        )
    }

    fn schema_with_table_and_matview(
        schema_id: &str,
        schema_name: &str,
        table: Table,
        matview: MaterializedView,
    ) -> SchemaModel {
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
            vec![matview],
            Vec::new(),
            Vec::new(),
        )
    }

    fn index_create(schema: &str, table: &str, index: Index) -> EditOperation {
        EditOperation::Create(EntityDraft::Index {
            schema: name(schema),
            table: name(table),
            index,
        })
    }

    fn index_update(target_name: &str, schema: &str, table: &str, index: Index) -> EditOperation {
        EditOperation::Update {
            target: EntityRef::with_parent_table(
                name(schema),
                name(table),
                name(target_name),
                EntityKind::Index,
            )
            .unwrap(),
            draft: EntityDraft::Index {
                schema: name(schema),
                table: name(table),
                index,
            },
        }
    }

    #[test]
    fn create_appends_a_btree_index_to_the_parent_table() {
        let existing = btree_index("idx_email", "orders_email_idx", "email");
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_indexes(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![existing.clone()],
            ),
        )];
        let added = btree_index("idx_id", "orders_id_idx", "id");
        apply_index(
            &mut schemas,
            &index_create("sales", "orders", added.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].tables()[0].indexes(), &[existing, added]);
        assert_eq!(schemas[0].tables()[0].columns()[0].name().as_str(), "id");
        assert_eq!(
            schemas[0].tables()[0].constraints()[0].name().as_str(),
            "orders_pkey"
        );
        assert_eq!(schemas[0].tables()[0].comment(), Some("kept"));
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
    }

    #[test]
    fn create_preserves_expression_partial_operator_class_and_include() {
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_indexes(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                Vec::new(),
            ),
        )];
        let created = rich_index();
        apply_index(
            &mut schemas,
            &index_create("sales", "orders", created.clone()),
        )
        .unwrap();

        let stored = &schemas[0].tables()[0].indexes()[0];
        assert_eq!(stored, &created);
        assert_eq!(
            stored.columns()[0].target().expression(),
            Some("lower(email)")
        );
        assert_eq!(stored.columns()[0].target().column(), None);
        assert_eq!(
            stored.columns()[0].operator_class(),
            Some("text_pattern_ops")
        );
        assert_eq!(
            stored.columns()[0]
                .operator_class_parameters()
                .and_then(|parameters| parameters.get("siglen")),
            Some(&"32".to_string())
        );
        assert_eq!(stored.include(), ["id".to_string(), "code".to_string()]);
        assert_eq!(stored.predicate(), Some("active"));
    }

    #[test]
    fn create_appends_an_index_to_a_materialized_view() {
        let existing = btree_index("idx_total", "order_totals_mv_total_idx", "total");
        let mut schemas = vec![schema_with_table_and_matview(
            "sch_sales",
            "sales",
            table_with_indexes(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                Vec::new(),
            ),
            simple_matview(
                "matview_order_totals",
                "order_totals_mv",
                vec![existing.clone()],
            ),
        )];
        let added = btree_index("idx_mv_id", "order_totals_mv_id_idx", "id");
        apply_index(
            &mut schemas,
            &index_create("sales", "order_totals_mv", added.clone()),
        )
        .unwrap();

        assert!(schemas[0].tables()[0].indexes().is_empty());
        assert_eq!(
            schemas[0].materialized_views()[0].indexes(),
            &[existing, added]
        );
        assert_eq!(schemas[0].materialized_views()[0].comment(), Some("kept"));
        assert_eq!(
            schemas[0].materialized_views()[0].columns()[0]
                .name()
                .as_str(),
            "total"
        );
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
    }

    #[test]
    fn create_index_with_an_absent_schema_is_an_error() {
        let original = vec![empty_schema_model("sch_hr", "hr", None)];
        let mut schemas = original.clone();
        let err = apply_index(
            &mut schemas,
            &index_create(
                "sales",
                "orders",
                btree_index("idx_id", "orders_id_idx", "id"),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyIndexError::SchemaNotFound {
                name: "sales".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn create_index_with_an_absent_parent_is_an_error() {
        let original = vec![empty_schema_model("sch_sales", "sales", None)];
        let mut schemas = original.clone();
        let err = apply_index(
            &mut schemas,
            &index_create(
                "sales",
                "orders",
                btree_index("idx_id", "orders_id_idx", "id"),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyIndexError::ParentNotFound {
                schema: "sales".into(),
                name: "orders".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn update_replaces_the_index_by_entity_id_and_preserves_siblings() {
        let btree = btree_index("idx_id", "orders_id_idx", "id");
        let email = btree_index("idx_email", "orders_email_idx", "email");
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_indexes(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![btree.clone(), email],
            ),
        )];
        let renamed = btree_index("idx_email", "orders_email_lower_idx", "email");
        apply_index(
            &mut schemas,
            &index_update("orders_email_idx", "sales", "orders", renamed.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].tables()[0].indexes(), &[btree, renamed]);
        assert_eq!(schemas[0].tables()[0].comment(), Some("kept"));
        assert_eq!(schemas[0].tables()[0].columns()[0].name().as_str(), "id");
        assert_eq!(
            schemas[0].tables()[0].constraints()[0].name().as_str(),
            "orders_pkey"
        );
    }

    #[test]
    fn update_looks_up_the_index_by_draft_entity_id_not_target_name() {
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_indexes(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![
                    btree_index("idx_id", "orders_id_idx", "id"),
                    btree_index("idx_email", "orders_email_idx", "email"),
                ],
            ),
        )];
        apply_index(
            &mut schemas,
            &index_update(
                "orders_id_idx",
                "sales",
                "orders",
                btree_index("idx_email", "orders_email_uniq_idx", "email"),
            ),
        )
        .unwrap();

        assert_eq!(schemas[0].tables()[0].indexes()[0].id().as_str(), "idx_id");
        assert_eq!(
            schemas[0].tables()[0].indexes()[0].name().as_str(),
            "orders_id_idx"
        );
        assert_eq!(
            schemas[0].tables()[0].indexes()[1].id().as_str(),
            "idx_email"
        );
        assert_eq!(
            schemas[0].tables()[0].indexes()[1].name().as_str(),
            "orders_email_uniq_idx"
        );
    }

    #[test]
    fn update_replaces_an_index_on_a_materialized_view() {
        let existing = btree_index("idx_total", "order_totals_mv_total_idx", "total");
        let mut schemas = vec![schema_with_table_and_matview(
            "sch_sales",
            "sales",
            table_with_indexes(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                Vec::new(),
            ),
            simple_matview("matview_order_totals", "order_totals_mv", vec![existing]),
        )];
        let updated = rich_index();
        apply_index(
            &mut schemas,
            &index_update(
                "order_totals_mv_total_idx",
                "sales",
                "order_totals_mv",
                Index::new(
                    id("idx_total"),
                    name("order_totals_mv_rich_idx"),
                    updated.unique(),
                    updated.method().clone(),
                    updated.columns().to_vec(),
                    updated.include().to_vec(),
                    updated.nulls_not_distinct(),
                    updated.predicate().map(str::to_string),
                ),
            ),
        )
        .unwrap();

        let stored = &schemas[0].materialized_views()[0].indexes()[0];
        assert_eq!(stored.id().as_str(), "idx_total");
        assert_eq!(stored.name().as_str(), "order_totals_mv_rich_idx");
        assert_eq!(
            stored.columns()[0].target().expression(),
            Some("lower(email)")
        );
        assert_eq!(
            stored.columns()[0].operator_class(),
            Some("text_pattern_ops")
        );
        assert_eq!(stored.include(), ["id".to_string(), "code".to_string()]);
        assert_eq!(stored.predicate(), Some("active"));
        assert!(schemas[0].tables()[0].indexes().is_empty());
    }

    #[test]
    fn update_of_an_unknown_index_entity_id_returns_a_typed_error() {
        let original = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_indexes(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![btree_index("idx_id", "orders_id_idx", "id")],
            ),
        )];
        let mut schemas = original.clone();
        let err = apply_index(
            &mut schemas,
            &index_update(
                "orders_email_idx",
                "sales",
                "orders",
                btree_index("idx_email", "orders_email_idx", "email"),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyIndexError::IndexNotFound {
                id: "idx_email".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn index_delete_is_not_applied() {
        let original = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_indexes(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![btree_index("idx_id", "orders_id_idx", "id")],
            ),
        )];
        let mut schemas = original.clone();
        let err = apply_index(
            &mut schemas,
            &EditOperation::Delete(
                EntityRef::with_parent_table(
                    name("sales"),
                    name("orders"),
                    name("orders_id_idx"),
                    EntityKind::Index,
                )
                .unwrap(),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyIndexError::IndexDeleteNotApplied {
                name: "orders_id_idx".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn partition_draft_is_rejected_by_apply_index() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let err = apply_index(&mut schemas, &EditOperation::Create(partition_draft())).unwrap_err();

        assert_eq!(
            err,
            ApplyIndexError::NotIndex {
                kind: EntityKind::Partition,
            }
        );
    }

    #[test]
    fn non_index_operations_are_rejected_by_apply_index() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let table_err = apply_index(
            &mut schemas,
            &table_create("sales", simple_table("tbl_orders", "orders", Vec::new())),
        )
        .unwrap_err();
        assert_eq!(
            table_err,
            ApplyIndexError::NotIndex {
                kind: EntityKind::Table,
            }
        );

        let constraint_err = apply_index(
            &mut schemas,
            &constraint_create(
                "sales",
                "orders",
                primary_key("con_pk", "orders_pkey", &["id"]),
            ),
        )
        .unwrap_err();
        assert_eq!(
            constraint_err,
            ApplyIndexError::NotIndex {
                kind: EntityKind::Constraint,
            }
        );
        assert!(schemas[0].tables().is_empty());
    }

    fn simple_view(view_id: &str, view_name: &str, body: &str) -> View {
        View::new(
            id(view_id),
            name(view_name),
            vec![ViewColumn::new(name("total"), data_type("bigint"), None)],
            Definition::new(body).unwrap(),
            vec![Reference::new("sales.orders", false).unwrap()],
            None,
            false,
            false,
            Some("kept".into()),
        )
    }

    fn schema_with_view(schema_id: &str, schema_name: &str, view: View) -> SchemaModel {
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
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            vec![view],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    fn view_create(schema: &str, view: View) -> EditOperation {
        EditOperation::Create(EntityDraft::View {
            schema: name(schema),
            view,
        })
    }

    fn view_update(target_name: &str, schema: &str, view: View) -> EditOperation {
        EditOperation::Update {
            target: EntityRef::new(name(schema), name(target_name), EntityKind::View).unwrap(),
            draft: EntityDraft::View {
                schema: name(schema),
                view,
            },
        }
    }

    fn matview_create(schema: &str, materialized_view: MaterializedView) -> EditOperation {
        EditOperation::Create(EntityDraft::MaterializedView {
            schema: name(schema),
            materialized_view,
        })
    }

    fn matview_update(
        target_name: &str,
        schema: &str,
        materialized_view: MaterializedView,
    ) -> EditOperation {
        EditOperation::Update {
            target: EntityRef::new(
                name(schema),
                name(target_name),
                EntityKind::MaterializedView,
            )
            .unwrap(),
            draft: EntityDraft::MaterializedView {
                schema: name(schema),
                materialized_view,
            },
        }
    }

    #[test]
    fn create_appends_a_view_to_the_owning_schema() {
        let sibling = simple_view(
            "view_order_totals",
            "order_totals",
            "SELECT count(*) AS total FROM sales.orders",
        );
        let mut schemas = vec![schema_with_view("sch_sales", "sales", sibling.clone())];
        let created = simple_view(
            "view_open_orders",
            "open_orders",
            "SELECT count(*) AS total FROM sales.orders WHERE open",
        );
        apply_view(&mut schemas, &view_create("sales", created.clone())).unwrap();

        assert_eq!(schemas[0].views(), &[sibling, created]);
        assert_eq!(schemas[0].tables()[0].name().as_str(), "orders");
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
        assert_eq!(schemas[0].comment(), Some("stock"));
    }

    #[test]
    fn create_first_view_in_an_existing_schema_is_valid() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let created = simple_view(
            "view_order_totals",
            "order_totals",
            "SELECT count(*) AS total FROM sales.orders",
        );
        apply_view(&mut schemas, &view_create("sales", created.clone())).unwrap();

        assert_eq!(schemas[0].views(), std::slice::from_ref(&created));
    }

    #[test]
    fn create_view_with_an_absent_schema_is_an_error() {
        let original = vec![empty_schema_model("sch_hr", "hr", None)];
        let mut schemas = original.clone();
        let err = apply_view(
            &mut schemas,
            &view_create(
                "sales",
                simple_view(
                    "view_order_totals",
                    "order_totals",
                    "SELECT count(*) AS total FROM sales.orders",
                ),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyViewError::SchemaNotFound {
                name: "sales".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn update_replaces_the_view_by_entity_id_and_preserves_siblings() {
        let totals = simple_view(
            "view_order_totals",
            "order_totals",
            "SELECT count(*) AS total FROM sales.orders",
        );
        let open = simple_view(
            "view_open_orders",
            "open_orders",
            "SELECT count(*) AS total FROM sales.orders WHERE open",
        );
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
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            vec![totals, open.clone()],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        let renamed = simple_view(
            "view_order_totals",
            "order_summaries",
            "SELECT count(*) AS total FROM sales.orders",
        );
        apply_view(
            &mut schemas,
            &view_update("order_totals", "sales", renamed.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].views(), &[renamed, open]);
        assert_eq!(schemas[0].tables()[0].name().as_str(), "orders");
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
        assert_eq!(schemas[0].name().as_str(), "sales");
    }

    #[test]
    fn update_stores_the_view_sql_body_as_is_without_parsing() {
        let mut schemas = vec![schema_with_view(
            "sch_sales",
            "sales",
            simple_view(
                "view_order_totals",
                "order_totals",
                "SELECT count(*) AS total FROM sales.orders",
            ),
        )];
        let body = "  SELECT  /* keep this */  1 AS amount\nFROM  sales.orders  WHERE  true  ";
        let updated = View::new(
            id("view_order_totals"),
            name("order_totals"),
            vec![ViewColumn::new(name("amount"), data_type("numeric"), None)],
            Definition::new(body).unwrap(),
            vec![Reference::new("sales.orders", false).unwrap()],
            None,
            false,
            false,
            Some("kept".into()),
        );
        apply_view(
            &mut schemas,
            &view_update("order_totals", "sales", updated.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].views()[0].definition().as_str(), body);
        assert_eq!(schemas[0].views()[0].columns()[0].name().as_str(), "amount");
        assert_eq!(
            schemas[0].views()[0].columns()[0].data_type().as_str(),
            "numeric"
        );
        assert_eq!(schemas[0].views()[0], updated);
    }

    #[test]
    fn update_view_does_not_rewrite_dependencies() {
        let original = simple_view(
            "view_order_totals",
            "order_totals",
            "SELECT count(*) AS total FROM sales.orders",
        );
        let mut schemas = vec![schema_with_view("sch_sales", "sales", original)];
        let renamed = simple_view(
            "view_order_totals",
            "order_summaries",
            "SELECT count(*) AS total FROM sales.orders",
        );
        apply_view(&mut schemas, &view_update("order_totals", "sales", renamed)).unwrap();

        assert_eq!(
            schemas[0].views()[0].dependencies()[0].qualified_name(),
            "sales.orders"
        );
    }

    #[test]
    fn rename_view_rejects_dependent_view_reference_without_mutation_or_history() {
        let base = simple_view("view_base", "base", "SELECT id FROM sales.orders");
        let wrapper = View::new(
            id("view_wrapper"),
            name("wrapper"),
            vec![ViewColumn::new(name("total"), data_type("bigint"), None)],
            Definition::new("SELECT 1").unwrap(),
            vec![Reference::new("sales.base", false).unwrap()],
            None,
            false,
            false,
            None,
        );
        let original = vec![with_views(
            &schema_with_view("sch_sales", "sales", base),
            vec![
                simple_view("view_base", "base", "SELECT id FROM sales.orders"),
                wrapper,
            ],
        )];
        let mut service = crate::editing::EditOperationService::new(original.clone(), vec![]);
        let renamed = simple_view("view_base", "renamed", "SELECT id FROM sales.orders");
        let error = service
            .apply(&view_update("base", "sales", renamed))
            .unwrap_err();
        let crate::editing::CommitError::Invalid(report) = error else {
            panic!("expected field diagnostic")
        };
        assert_eq!(
            report.diagnostics()[0].kind(),
            &crate::editing::DiagnosticKind::UnsupportedRename {
                entity: "view_wrapper".into(),
                field: "definition".into(),
            }
        );
        assert_eq!(service.schemas(), original);
        assert!(!service.can_undo());
    }

    #[test]
    fn update_looks_up_the_view_by_draft_entity_id_not_target_name() {
        let mut schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![
                simple_view(
                    "view_order_totals",
                    "order_totals",
                    "SELECT count(*) AS total FROM sales.orders",
                ),
                simple_view(
                    "view_open_orders",
                    "open_orders",
                    "SELECT count(*) AS total FROM sales.orders WHERE open",
                ),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        apply_view(
            &mut schemas,
            &view_update(
                "order_totals",
                "sales",
                simple_view(
                    "view_open_orders",
                    "open_summaries",
                    "SELECT count(*) AS total FROM sales.orders WHERE open",
                ),
            ),
        )
        .unwrap();

        assert_eq!(schemas[0].views()[0].id().as_str(), "view_order_totals");
        assert_eq!(schemas[0].views()[0].name().as_str(), "order_totals");
        assert_eq!(schemas[0].views()[1].id().as_str(), "view_open_orders");
        assert_eq!(schemas[0].views()[1].name().as_str(), "open_summaries");
    }

    #[test]
    fn update_of_an_unknown_view_entity_id_returns_a_typed_error() {
        let original = vec![schema_with_view(
            "sch_sales",
            "sales",
            simple_view(
                "view_order_totals",
                "order_totals",
                "SELECT count(*) AS total FROM sales.orders",
            ),
        )];
        let mut schemas = original.clone();
        let err = apply_view(
            &mut schemas,
            &view_update(
                "customers",
                "sales",
                simple_view(
                    "view_customers",
                    "customers",
                    "SELECT count(*) AS total FROM sales.customers",
                ),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyViewError::ViewNotFound {
                id: "view_customers".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn view_delete_is_not_applied() {
        let original = vec![schema_with_view(
            "sch_sales",
            "sales",
            simple_view(
                "view_order_totals",
                "order_totals",
                "SELECT count(*) AS total FROM sales.orders",
            ),
        )];
        let mut schemas = original.clone();
        let err = apply_view(
            &mut schemas,
            &EditOperation::Delete(
                EntityRef::new(name("sales"), name("order_totals"), EntityKind::View).unwrap(),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyViewError::ViewDeleteNotApplied {
                name: "order_totals".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn partition_draft_is_rejected_by_apply_view() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let err = apply_view(&mut schemas, &EditOperation::Create(partition_draft())).unwrap_err();

        assert_eq!(
            err,
            ApplyViewError::NotView {
                kind: EntityKind::Partition,
            }
        );
        assert!(schemas[0].views().is_empty());
    }

    #[test]
    fn non_view_operations_are_rejected_by_apply_view() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let table_err = apply_view(
            &mut schemas,
            &table_create("sales", simple_table("tbl_orders", "orders", Vec::new())),
        )
        .unwrap_err();
        assert_eq!(
            table_err,
            ApplyViewError::NotView {
                kind: EntityKind::Table,
            }
        );

        let matview_err = apply_view(
            &mut schemas,
            &matview_create(
                "sales",
                simple_matview("matview_order_totals", "order_totals_mv", Vec::new()),
            ),
        )
        .unwrap_err();
        assert_eq!(
            matview_err,
            ApplyViewError::NotView {
                kind: EntityKind::MaterializedView,
            }
        );
        assert!(schemas[0].views().is_empty());
        assert!(schemas[0].materialized_views().is_empty());
    }

    #[test]
    fn create_appends_a_materialized_view_to_the_owning_schema() {
        let sibling = simple_matview(
            "matview_order_totals",
            "order_totals_mv",
            vec![btree_index(
                "idx_total",
                "order_totals_mv_total_idx",
                "total",
            )],
        );
        let mut schemas = vec![schema_with_table_and_matview(
            "sch_sales",
            "sales",
            simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]),
            sibling.clone(),
        )];
        let created = simple_matview("matview_open_orders", "open_orders_mv", Vec::new());
        apply_materialized_view(&mut schemas, &matview_create("sales", created.clone())).unwrap();

        assert_eq!(schemas[0].materialized_views(), &[sibling, created]);
        assert_eq!(schemas[0].tables()[0].name().as_str(), "orders");
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
        assert_eq!(schemas[0].comment(), Some("stock"));
    }

    #[test]
    fn create_first_materialized_view_in_an_existing_schema_is_valid() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let created = simple_matview("matview_order_totals", "order_totals_mv", Vec::new());
        apply_materialized_view(&mut schemas, &matview_create("sales", created.clone())).unwrap();

        assert_eq!(
            schemas[0].materialized_views(),
            std::slice::from_ref(&created)
        );
    }

    #[test]
    fn create_materialized_view_with_an_absent_schema_is_an_error() {
        let original = vec![empty_schema_model("sch_hr", "hr", None)];
        let mut schemas = original.clone();
        let err = apply_materialized_view(
            &mut schemas,
            &matview_create(
                "sales",
                simple_matview("matview_order_totals", "order_totals_mv", Vec::new()),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyMaterializedViewError::SchemaNotFound {
                name: "sales".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn update_replaces_the_materialized_view_by_entity_id_and_preserves_siblings() {
        let totals = simple_matview("matview_order_totals", "order_totals_mv", Vec::new());
        let open = simple_matview("matview_open_orders", "open_orders_mv", Vec::new());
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
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            Vec::new(),
            vec![totals, open.clone()],
            Vec::new(),
            Vec::new(),
        )];
        let renamed = simple_matview("matview_order_totals", "order_summaries_mv", Vec::new());
        apply_materialized_view(
            &mut schemas,
            &matview_update("order_totals_mv", "sales", renamed.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].materialized_views(), &[renamed, open]);
        assert_eq!(schemas[0].tables()[0].name().as_str(), "orders");
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
        assert_eq!(schemas[0].name().as_str(), "sales");
    }

    #[test]
    fn update_stores_the_materialized_view_sql_body_as_is_without_parsing() {
        let mut schemas = vec![schema_with_table_and_matview(
            "sch_sales",
            "sales",
            simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]),
            simple_matview("matview_order_totals", "order_totals_mv", Vec::new()),
        )];
        let body = "  SELECT  /* keep this */  1 AS amount\nFROM  sales.orders  WHERE  true  ";
        let updated = MaterializedView::new(
            id("matview_order_totals"),
            name("order_totals_mv"),
            vec![ViewColumn::new(name("amount"), data_type("numeric"), None)],
            Definition::new(body).unwrap(),
            vec![Reference::new("sales.orders", false).unwrap()],
            true,
            Vec::new(),
            Some("kept".into()),
        );
        apply_materialized_view(
            &mut schemas,
            &matview_update("order_totals_mv", "sales", updated.clone()),
        )
        .unwrap();

        assert_eq!(
            schemas[0].materialized_views()[0].definition().as_str(),
            body
        );
        assert_eq!(
            schemas[0].materialized_views()[0].columns()[0]
                .name()
                .as_str(),
            "amount"
        );
        assert_eq!(schemas[0].materialized_views()[0], updated);
    }

    #[test]
    fn update_materialized_view_does_not_rewrite_dependencies() {
        let original = simple_matview("matview_order_totals", "order_totals_mv", Vec::new());
        let mut schemas = vec![schema_with_table_and_matview(
            "sch_sales",
            "sales",
            simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]),
            original,
        )];
        let renamed = simple_matview("matview_order_totals", "order_summaries_mv", Vec::new());
        apply_materialized_view(
            &mut schemas,
            &matview_update("order_totals_mv", "sales", renamed),
        )
        .unwrap();

        assert_eq!(
            schemas[0].materialized_views()[0].dependencies()[0].qualified_name(),
            "sales.orders"
        );
    }

    #[test]
    fn rename_materialized_view_rejects_dependent_view_reference_without_mutation_or_history() {
        let matview = simple_matview("matview_order_totals", "order_totals_mv", Vec::new());
        let wrapper = View::new(
            id("view_wrapper"),
            name("wrapper"),
            vec![ViewColumn::new(name("total"), data_type("bigint"), None)],
            Definition::new("SELECT 1").unwrap(),
            vec![Reference::new("sales.order_totals_mv", false).unwrap()],
            None,
            false,
            false,
            None,
        );
        let schema = with_views(
            &schema_with_table_and_matview(
                "sch_sales",
                "sales",
                simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]),
                matview,
            ),
            vec![wrapper],
        );
        let original = vec![schema];
        let mut service = crate::editing::EditOperationService::new(original.clone(), vec![]);
        let renamed = simple_matview("matview_order_totals", "renamed_mv", Vec::new());
        let error = service
            .apply(&matview_update("order_totals_mv", "sales", renamed))
            .unwrap_err();
        let crate::editing::CommitError::Invalid(report) = error else {
            panic!("expected field diagnostic")
        };
        assert_eq!(
            report.diagnostics()[0].kind(),
            &crate::editing::DiagnosticKind::UnsupportedRename {
                entity: "view_wrapper".into(),
                field: "definition".into(),
            }
        );
        assert_eq!(service.schemas(), original);
        assert!(!service.can_undo());
    }

    #[test]
    fn update_materialized_view_keeps_indexes_carried_on_the_draft() {
        let existing = btree_index("idx_total", "order_totals_mv_total_idx", "total");
        let mut schemas = vec![schema_with_table_and_matview(
            "sch_sales",
            "sales",
            simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]),
            simple_matview(
                "matview_order_totals",
                "order_totals_mv",
                vec![existing.clone()],
            ),
        )];
        let body = "SELECT count(*) AS total FROM sales.orders WHERE active";
        let updated = MaterializedView::new(
            id("matview_order_totals"),
            name("order_totals_mv"),
            vec![ViewColumn::new(name("total"), data_type("bigint"), None)],
            Definition::new(body).unwrap(),
            vec![Reference::new("sales.orders", false).unwrap()],
            true,
            vec![existing.clone()],
            Some("kept".into()),
        );
        apply_materialized_view(
            &mut schemas,
            &matview_update("order_totals_mv", "sales", updated),
        )
        .unwrap();

        assert_eq!(
            schemas[0].materialized_views()[0].indexes(),
            std::slice::from_ref(&existing)
        );
        assert_eq!(
            schemas[0].materialized_views()[0].definition().as_str(),
            body
        );
    }

    #[test]
    fn update_materialized_view_replaces_indexes_with_the_draft_value() {
        let existing = btree_index("idx_total", "order_totals_mv_total_idx", "total");
        let mut schemas = vec![schema_with_table_and_matview(
            "sch_sales",
            "sales",
            simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]),
            simple_matview("matview_order_totals", "order_totals_mv", vec![existing]),
        )];
        apply_materialized_view(
            &mut schemas,
            &matview_update(
                "order_totals_mv",
                "sales",
                simple_matview("matview_order_totals", "order_totals_mv", Vec::new()),
            ),
        )
        .unwrap();

        assert!(schemas[0].materialized_views()[0].indexes().is_empty());
    }

    #[test]
    fn update_looks_up_the_materialized_view_by_draft_entity_id_not_target_name() {
        let mut schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![
                simple_matview("matview_order_totals", "order_totals_mv", Vec::new()),
                simple_matview("matview_open_orders", "open_orders_mv", Vec::new()),
            ],
            Vec::new(),
            Vec::new(),
        )];
        apply_materialized_view(
            &mut schemas,
            &matview_update(
                "order_totals_mv",
                "sales",
                simple_matview("matview_open_orders", "open_summaries_mv", Vec::new()),
            ),
        )
        .unwrap();

        assert_eq!(
            schemas[0].materialized_views()[0].id().as_str(),
            "matview_order_totals"
        );
        assert_eq!(
            schemas[0].materialized_views()[0].name().as_str(),
            "order_totals_mv"
        );
        assert_eq!(
            schemas[0].materialized_views()[1].id().as_str(),
            "matview_open_orders"
        );
        assert_eq!(
            schemas[0].materialized_views()[1].name().as_str(),
            "open_summaries_mv"
        );
    }

    #[test]
    fn update_of_an_unknown_materialized_view_entity_id_returns_a_typed_error() {
        let original = vec![schema_with_table_and_matview(
            "sch_sales",
            "sales",
            simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]),
            simple_matview("matview_order_totals", "order_totals_mv", Vec::new()),
        )];
        let mut schemas = original.clone();
        let err = apply_materialized_view(
            &mut schemas,
            &matview_update(
                "customers_mv",
                "sales",
                simple_matview("matview_customers", "customers_mv", Vec::new()),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyMaterializedViewError::MaterializedViewNotFound {
                id: "matview_customers".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn materialized_view_delete_is_not_applied() {
        let original = vec![schema_with_table_and_matview(
            "sch_sales",
            "sales",
            simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]),
            simple_matview("matview_order_totals", "order_totals_mv", Vec::new()),
        )];
        let mut schemas = original.clone();
        let err = apply_materialized_view(
            &mut schemas,
            &EditOperation::Delete(
                EntityRef::new(
                    name("sales"),
                    name("order_totals_mv"),
                    EntityKind::MaterializedView,
                )
                .unwrap(),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyMaterializedViewError::MaterializedViewDeleteNotApplied {
                name: "order_totals_mv".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn partition_draft_is_rejected_by_apply_materialized_view() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let err = apply_materialized_view(&mut schemas, &EditOperation::Create(partition_draft()))
            .unwrap_err();

        assert_eq!(
            err,
            ApplyMaterializedViewError::NotMaterializedView {
                kind: EntityKind::Partition,
            }
        );
        assert!(schemas[0].materialized_views().is_empty());
    }

    #[test]
    fn non_materialized_view_operations_are_rejected_by_apply_materialized_view() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let table_err = apply_materialized_view(
            &mut schemas,
            &table_create("sales", simple_table("tbl_orders", "orders", Vec::new())),
        )
        .unwrap_err();
        assert_eq!(
            table_err,
            ApplyMaterializedViewError::NotMaterializedView {
                kind: EntityKind::Table,
            }
        );

        let view_err = apply_materialized_view(
            &mut schemas,
            &view_create(
                "sales",
                simple_view(
                    "view_order_totals",
                    "order_totals",
                    "SELECT count(*) AS total FROM sales.orders",
                ),
            ),
        )
        .unwrap_err();
        assert_eq!(
            view_err,
            ApplyMaterializedViewError::NotMaterializedView {
                kind: EntityKind::View,
            }
        );
        assert!(schemas[0].tables().is_empty());
        assert!(schemas[0].views().is_empty());
    }

    fn arg(ty: &str) -> Argument {
        Argument::new(None, data_type(ty), ArgumentMode::In, None)
    }

    fn simple_function(
        function_id: &str,
        function_name: &str,
        arg_types: &[&str],
        body: &str,
    ) -> Function {
        function_with_arguments(
            function_id,
            function_name,
            arg_types.iter().copied().map(arg).collect(),
            body,
        )
    }

    fn function_with_arguments(
        function_id: &str,
        function_name: &str,
        arguments: Vec<Argument>,
        body: &str,
    ) -> Function {
        Function::new(
            id(function_id),
            name(function_name),
            arguments,
            data_type("integer"),
            false,
            Language::new("sql").unwrap(),
            Volatility::Immutable,
            RoutineSecurity::Invoker,
            Vec::new(),
            true,
            ParallelSafety::Safe,
            false,
            100.0,
            0.0,
            SourceCode::new(body).unwrap(),
            Some("kept".into()),
        )
    }

    fn simple_procedure(
        procedure_id: &str,
        procedure_name: &str,
        arg_types: &[&str],
        body: &str,
    ) -> Procedure {
        Procedure::new(
            id(procedure_id),
            name(procedure_name),
            arg_types.iter().copied().map(arg).collect(),
            Language::new("sql").unwrap(),
            RoutineSecurity::Invoker,
            Vec::new(),
            SourceCode::new(body).unwrap(),
            Some("kept".into()),
        )
    }

    fn simple_trigger(trigger_id: &str, trigger_name: &str) -> Trigger {
        Trigger::new(
            id(trigger_id),
            name(trigger_name),
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            Reference::new("audit.log_change", false).unwrap(),
            Vec::new(),
            None,
            None,
            None,
            None,
            true,
            None,
            Some("kept".into()),
        )
    }

    fn schema_with_function(schema_id: &str, schema_name: &str, function: Function) -> SchemaModel {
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
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            Vec::new(),
            Vec::new(),
            vec![function],
            Vec::new(),
        )
    }

    fn schema_with_procedure(
        schema_id: &str,
        schema_name: &str,
        procedure: Procedure,
    ) -> SchemaModel {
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
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![procedure],
        )
    }

    fn table_with_triggers(
        table_id: &str,
        table_name: &str,
        columns: Vec<Column>,
        triggers: Vec<Trigger>,
    ) -> Table {
        Table::new(
            id(table_id),
            name(table_name),
            Some("kept".into()),
            false,
            columns,
            Vec::new(),
            Vec::new(),
            triggers,
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn function_create(schema: &str, function: Function) -> EditOperation {
        EditOperation::Create(EntityDraft::Function {
            schema: name(schema),
            function,
        })
    }

    fn function_update(target_name: &str, schema: &str, function: Function) -> EditOperation {
        EditOperation::Update {
            target: EntityRef::new(name(schema), name(target_name), EntityKind::Function).unwrap(),
            draft: EntityDraft::Function {
                schema: name(schema),
                function,
            },
        }
    }

    fn procedure_create(schema: &str, procedure: Procedure) -> EditOperation {
        EditOperation::Create(EntityDraft::Procedure {
            schema: name(schema),
            procedure,
        })
    }

    fn procedure_update(target_name: &str, schema: &str, procedure: Procedure) -> EditOperation {
        EditOperation::Update {
            target: EntityRef::new(name(schema), name(target_name), EntityKind::Procedure).unwrap(),
            draft: EntityDraft::Procedure {
                schema: name(schema),
                procedure,
            },
        }
    }

    fn trigger_create(schema: &str, table: &str, trigger: Trigger) -> EditOperation {
        EditOperation::Create(EntityDraft::Trigger {
            schema: name(schema),
            table: name(table),
            trigger,
        })
    }

    fn trigger_update(
        target_name: &str,
        schema: &str,
        table: &str,
        trigger: Trigger,
    ) -> EditOperation {
        EditOperation::Update {
            target: EntityRef::with_parent_table(
                name(schema),
                name(table),
                name(target_name),
                EntityKind::Trigger,
            )
            .unwrap(),
            draft: EntityDraft::Trigger {
                schema: name(schema),
                table: name(table),
                trigger,
            },
        }
    }

    #[test]
    fn create_appends_a_function_to_the_owning_schema() {
        let sibling = simple_function("fn_add_int", "add", &["integer"], "SELECT 1");
        let mut schemas = vec![schema_with_function("sch_sales", "sales", sibling.clone())];
        let created = simple_function("fn_add_text", "add", &["text"], "SELECT 2");
        apply_function(&mut schemas, &function_create("sales", created.clone())).unwrap();

        assert_eq!(schemas[0].functions(), &[sibling, created]);
        assert_eq!(schemas[0].tables()[0].name().as_str(), "orders");
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
        assert_eq!(schemas[0].comment(), Some("stock"));
    }

    #[test]
    fn create_first_function_in_an_existing_schema_is_valid() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let created = simple_function("fn_add_int", "add", &["integer"], "SELECT 1");
        apply_function(&mut schemas, &function_create("sales", created.clone())).unwrap();

        assert_eq!(schemas[0].functions(), std::slice::from_ref(&created));
    }

    #[test]
    fn create_appends_function_overloads_with_the_same_name_and_different_ids() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let int_overload = simple_function("fn_add_int", "add", &["integer"], "SELECT 1");
        let text_overload = simple_function("fn_add_text", "add", &["text"], "SELECT 2");
        apply_function(
            &mut schemas,
            &function_create("sales", int_overload.clone()),
        )
        .unwrap();
        apply_function(
            &mut schemas,
            &function_create("sales", text_overload.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].functions(), &[int_overload, text_overload]);
        assert_eq!(schemas[0].functions()[0].name().as_str(), "add");
        assert_eq!(schemas[0].functions()[1].name().as_str(), "add");
        assert_ne!(
            schemas[0].functions()[0].id(),
            schemas[0].functions()[1].id()
        );
    }

    #[test]
    fn create_function_with_an_absent_schema_is_an_error() {
        let original = vec![empty_schema_model("sch_hr", "hr", None)];
        let mut schemas = original.clone();
        let err = apply_function(
            &mut schemas,
            &function_create(
                "sales",
                simple_function("fn_add_int", "add", &["integer"], "SELECT 1"),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyFunctionError::SchemaNotFound {
                name: "sales".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn update_replaces_the_function_by_entity_id_and_does_not_clobber_an_overload_sibling() {
        let int_overload = simple_function("fn_add_int", "add", &["integer"], "SELECT 1");
        let text_overload = simple_function("fn_add_text", "add", &["text"], "SELECT 2");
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
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            Vec::new(),
            Vec::new(),
            vec![int_overload, text_overload.clone()],
            Vec::new(),
        )];
        let renamed = simple_function("fn_add_int", "plus", &["integer"], "SELECT 1");
        apply_function(
            &mut schemas,
            &function_update("add", "sales", renamed.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].functions(), &[renamed, text_overload]);
        assert_eq!(schemas[0].tables()[0].name().as_str(), "orders");
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
        assert_eq!(schemas[0].name().as_str(), "sales");
    }

    #[test]
    fn update_stores_the_function_source_body_as_is_without_parsing() {
        let mut schemas = vec![schema_with_function(
            "sch_sales",
            "sales",
            simple_function("fn_add_int", "add", &["integer"], "SELECT 1"),
        )];
        let body = "  SELECT  /* keep this */  $1 + 1  \n";
        let updated = simple_function("fn_add_int", "add", &["integer"], body);
        apply_function(
            &mut schemas,
            &function_update("add", "sales", updated.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].functions()[0].source_code().as_str(), body);
        assert_eq!(schemas[0].functions()[0], updated);
    }

    #[test]
    fn rename_function_preserves_trigger_reference() {
        let function = simple_function("fn_validate", "validate", &[], "SELECT 1");
        let trigger = Trigger::new(
            id("trg_check"),
            name("check"),
            TriggerTiming::Before,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            Reference::new("sales.validate", false).unwrap(),
            Vec::new(),
            None,
            None,
            None,
            None,
            true,
            None,
            None,
        );
        let table = table_with_triggers(
            "tbl_orders",
            "orders",
            vec![simple_column("col_id", "id")],
            vec![trigger],
        );
        let original = vec![with_tables(
            &schema_with_function("sch_sales", "sales", function),
            vec![table],
        )];
        let mut service = crate::editing::EditOperationService::new(original.clone(), vec![]);
        let renamed = simple_function("fn_validate", "verify", &[], "SELECT 1");
        service
            .apply(&function_update("validate", "sales", renamed))
            .unwrap();

        assert_eq!(
            service.schemas()[0].tables()[0].triggers()[0]
                .function()
                .qualified_name(),
            "sales.verify"
        );
        let changed = service.schemas().to_vec();
        assert!(service.undo());
        assert_eq!(service.schemas(), original);
        assert!(service.redo());
        assert_eq!(service.schemas(), changed);
    }

    fn trigger_bound_to(
        trigger_id: &str,
        function_reference: &str,
        constraint_table: Option<&str>,
    ) -> Trigger {
        Trigger::new(
            id(trigger_id),
            name(trigger_id),
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            Reference::new(function_reference, false).unwrap(),
            Vec::new(),
            None,
            None,
            None,
            None,
            true,
            constraint_table.map(|table| {
                crate::model::ConstraintTriggerDetails::new(
                    Deferrability::NotDeferrable,
                    Some(Reference::new(table, false).unwrap()),
                )
            }),
            None,
        )
    }

    /// Two schemas: `app` holds the functions and table `t`, `other` holds
    /// table `u`; each table carries the triggers given for it.
    fn trigger_function_world(
        app_functions: Vec<Function>,
        other_functions: Vec<Function>,
        triggers_on_app_table: Vec<Trigger>,
        triggers_on_other_table: Vec<Trigger>,
    ) -> Vec<SchemaModel> {
        let app_table = table_with_triggers(
            "tbl_t",
            "t",
            vec![simple_column("col_t", "id")],
            triggers_on_app_table,
        );
        let other_table = table_with_triggers(
            "tbl_u",
            "u",
            vec![simple_column("col_u", "id")],
            triggers_on_other_table,
        );
        vec![
            with_functions(
                &with_tables(&empty_schema_model("sch_app", "app", None), vec![app_table]),
                app_functions,
            ),
            with_functions(
                &with_tables(
                    &empty_schema_model("sch_other", "other", None),
                    vec![other_table],
                ),
                other_functions,
            ),
        ]
    }

    fn trigger_function_references(schemas: &[SchemaModel]) -> Vec<(String, String)> {
        let mut references: Vec<(String, String)> = schemas
            .iter()
            .flat_map(SchemaModel::tables)
            .flat_map(Table::triggers)
            .map(|trigger| {
                (
                    trigger.id().as_str().to_string(),
                    trigger.function().qualified_name().to_string(),
                )
            })
            .collect();
        references.sort();
        references
    }

    /// Write the model as a project and read it back through the project
    /// reader, so every cross-reference rule of the loader is exercised.
    fn write_then_load(schemas: &[SchemaModel]) -> Result<(), String> {
        let layout = crate::layout::LayoutSnapshot::new();
        let file_set = crate::project::write_project(&crate::project::ProjectWriteInput::new(
            schemas,
            &[],
            &layout,
        ))
        .map_err(|error| format!("write_project refused the model: {error}"))?;
        let manifest: serde_json::Value =
            serde_json::from_str(file_set.manifest()).map_err(|error| error.to_string())?;
        let layout_value: serde_json::Value =
            serde_json::from_str(file_set.layout()).map_err(|error| error.to_string())?;
        let mut schema_files = std::collections::HashMap::new();
        for file in file_set.schemas() {
            let value: serde_json::Value =
                serde_json::from_str(file.contents()).map_err(|error| error.to_string())?;
            schema_files.insert(file.path().to_string(), value);
        }
        crate::project::load_project(manifest, &schema_files, layout_value)
            .map(|_| ())
            .map_err(|error| format!("load_project refused the saved model: {error}"))
    }

    /// Apply the function update, require the result to write and load, and
    /// require exact undo and redo. Returns the model after the edit.
    fn apply_function_update_through_service(
        original: &[SchemaModel],
        old_name: &str,
        renamed: Function,
    ) -> Vec<SchemaModel> {
        let mut service = crate::editing::EditOperationService::new(original.to_vec(), vec![]);
        service
            .apply(&function_update(old_name, "app", renamed))
            .unwrap();
        let changed = service.schemas().to_vec();
        write_then_load(&changed).unwrap();
        assert!(service.undo());
        assert_eq!(service.schemas(), original);
        assert!(service.redo());
        assert_eq!(service.schemas(), changed);
        changed
    }

    fn three_triggers_on(function_reference: &str) -> (Vec<Trigger>, Vec<Trigger>) {
        (
            vec![
                trigger_bound_to("trg_plain", function_reference, None),
                trigger_bound_to("trg_constraint", function_reference, Some("app.t")),
            ],
            vec![trigger_bound_to("trg_other", function_reference, None)],
        )
    }

    fn references_all(schemas: &[SchemaModel], expected: &str) {
        assert_eq!(
            trigger_function_references(schemas),
            ["trg_constraint", "trg_other", "trg_plain"]
                .map(|trigger| (trigger.to_string(), expected.to_string())),
        );
    }

    #[test]
    fn rename_function_overload_keeps_triggers_bound_to_the_no_argument_overload() {
        let (on_app, on_other) = three_triggers_on("app.notify");
        let original = trigger_function_world(
            vec![
                simple_function("fn_notify", "notify", &[], "SELECT 1"),
                simple_function("fn_notify_text", "notify", &["text"], "SELECT 2"),
            ],
            Vec::new(),
            on_app,
            on_other,
        );
        let changed = apply_function_update_through_service(
            &original,
            "notify",
            simple_function("fn_notify_text", "notify_text", &["text"], "SELECT 2"),
        );
        references_all(&changed, "app.notify");
    }

    #[test]
    fn rename_the_trigger_overload_rebinds_triggers_while_a_sibling_keeps_the_name() {
        let (on_app, on_other) = three_triggers_on("app.notify");
        let original = trigger_function_world(
            vec![
                simple_function("fn_notify", "notify", &[], "SELECT 1"),
                simple_function("fn_notify_text", "notify", &["text"], "SELECT 2"),
            ],
            Vec::new(),
            on_app,
            on_other,
        );
        let changed = apply_function_update_through_service(
            &original,
            "notify",
            simple_function("fn_notify", "notify_trigger", &[], "SELECT 1"),
        );
        references_all(&changed, "app.notify_trigger");
        assert_eq!(changed[0].functions()[1].name().as_str(), "notify");
    }

    #[test]
    fn rename_the_sole_function_with_arguments_still_rebinds_its_triggers() {
        let (on_app, on_other) = three_triggers_on("app.notify");
        let original = trigger_function_world(
            vec![simple_function(
                "fn_notify_text",
                "notify",
                &["text"],
                "SELECT 2",
            )],
            Vec::new(),
            on_app,
            on_other,
        );
        let changed = apply_function_update_through_service(
            &original,
            "notify",
            simple_function("fn_notify_text", "notify_text", &["text"], "SELECT 2"),
        );
        references_all(&changed, "app.notify_text");
    }

    #[test]
    fn zero_input_overload_is_identified_by_input_arguments_not_all_arguments() {
        let out_only = || {
            function_with_arguments(
                "fn_audit_out",
                "audit",
                vec![Argument::new(
                    Some(name("r")),
                    data_type("integer"),
                    ArgumentMode::Out,
                    None,
                )],
                "SELECT 1",
            )
        };
        let in_overload = || simple_function("fn_audit_in", "audit", &["integer"], "SELECT 2");
        let (on_app, on_other) = three_triggers_on("app.audit");
        let original = trigger_function_world(
            vec![out_only(), in_overload()],
            Vec::new(),
            on_app,
            on_other,
        );

        let renamed_out = function_with_arguments(
            "fn_audit_out",
            "audit_out",
            out_only().arguments().to_vec(),
            "SELECT 1",
        );
        let after_out = apply_function_update_through_service(&original, "audit", renamed_out);
        references_all(&after_out, "app.audit_out");

        let after_in = apply_function_update_through_service(
            &original,
            "audit",
            simple_function("fn_audit_in", "audit_in", &["integer"], "SELECT 2"),
        );
        references_all(&after_in, "app.audit");
    }

    /// Driven range for the function rename: generated worlds of overloaded
    /// functions in two schemas, with plain and constraint triggers that
    /// name them, checked against PostgreSQL's binding rule (the unique
    /// zero-input overload of that name, else the sole function of that
    /// name, else nothing).
    mod function_rename_driven {
        use super::*;
        use crate::editing::validate_name_uniqueness;
        use proptest::prelude::*;
        use proptest::strategy::ValueTree;
        use proptest::test_runner::{Config, TestCaseError, TestRunner};

        const SCHEMAS: [&str; 2] = ["app", "other"];
        const NAMES: [&str; 2] = ["notify", "audit"];
        const MODES: [ArgumentMode; 5] = [
            ArgumentMode::In,
            ArgumentMode::Out,
            ArgumentMode::InOut,
            ArgumentMode::Variadic,
            ArgumentMode::Table,
        ];
        const TYPES: [&str; 3] = ["integer", "text", "boolean"];
        const FRESH_NAME: &str = "renamed_fn";

        #[derive(Debug, Clone)]
        struct FunctionSpec {
            schema: usize,
            name: usize,
            arguments: Vec<(usize, usize)>,
        }

        #[derive(Debug, Clone)]
        struct TriggerSpec {
            reference_schema: usize,
            reference_name: usize,
            constraint: bool,
            on_other_table: bool,
        }

        #[derive(Debug, Clone)]
        struct WorldSpec {
            functions: Vec<FunctionSpec>,
            triggers: Vec<TriggerSpec>,
            pick: usize,
        }

        #[derive(Debug, Default, Clone, Copy)]
        struct Tally {
            driven: usize,
            rewritten: usize,
            kept_bound: usize,
            unbound: usize,
        }

        fn world_strategy() -> impl Strategy<Value = WorldSpec> {
            let function = (
                0..4usize,
                0..NAMES.len(),
                prop::collection::vec((0..MODES.len(), 0..TYPES.len()), 0..=3),
            )
                .prop_map(|(schema_roll, name, arguments)| FunctionSpec {
                    schema: usize::from(schema_roll == 0),
                    name,
                    arguments,
                });
            let trigger = (0..2usize, 0..NAMES.len(), any::<bool>(), any::<bool>()).prop_map(
                |(reference_schema, reference_name, constraint, on_other_table)| TriggerSpec {
                    reference_schema,
                    reference_name,
                    constraint,
                    on_other_table,
                },
            );
            (
                prop::collection::vec(function, 1..=4),
                prop::collection::vec(trigger, 1..=6),
                any::<usize>(),
            )
                .prop_map(|(functions, triggers, pick)| WorldSpec {
                    functions,
                    triggers,
                    pick,
                })
        }

        fn build_function(index: usize, spec: &FunctionSpec, function_name: &str) -> Function {
            function_with_arguments(
                &format!("fn_{index}"),
                function_name,
                spec.arguments
                    .iter()
                    .map(|&(mode, ty)| Argument::new(None, data_type(TYPES[ty]), MODES[mode], None))
                    .collect(),
                "SELECT 1",
            )
        }

        fn worlds_schemas(
            accepted: &[(usize, usize, Function)],
            triggers: &[Trigger],
            on_other: &[Trigger],
        ) -> Vec<SchemaModel> {
            let in_schema = |schema: usize| {
                accepted
                    .iter()
                    .filter(|(_, owner, _)| *owner == schema)
                    .map(|(_, _, function)| function.clone())
                    .collect::<Vec<_>>()
            };
            trigger_function_world(
                in_schema(0),
                in_schema(1),
                triggers.to_vec(),
                on_other.to_vec(),
            )
        }

        /// PostgreSQL's rule, written from the mode of each argument rather
        /// than from the code under test.
        fn bound_function(schemas: &[SchemaModel], reference: &str) -> Option<String> {
            let (schema_name, function_name) = reference.split_once('.')?;
            let schema = schemas
                .iter()
                .find(|schema| schema.name().as_str() == schema_name)?;
            let named: Vec<&Function> = schema
                .functions()
                .iter()
                .filter(|function| function.name().as_str() == function_name)
                .collect();
            let zero_input: Vec<&&Function> = named
                .iter()
                .filter(|function| {
                    function.arguments().iter().all(|argument| {
                        matches!(argument.mode(), ArgumentMode::Out | ArgumentMode::Table)
                    })
                })
                .collect();
            match (zero_input.len(), named.len()) {
                (1, _) => Some(zero_input[0].id().as_str().to_string()),
                (_, 1) => Some(named[0].id().as_str().to_string()),
                _ => None,
            }
        }

        fn all_triggers(schemas: &[SchemaModel]) -> Vec<(String, String)> {
            trigger_function_references(schemas)
        }

        fn drive_world(spec: &WorldSpec, tally: &mut Tally) -> Result<(), String> {
            let mut accepted: Vec<(usize, usize, Function)> = Vec::new();
            for (index, function_spec) in spec.functions.iter().enumerate() {
                let function = build_function(index, function_spec, NAMES[function_spec.name]);
                let report = validate_name_uniqueness(
                    &worlds_schemas(&accepted, &[], &[]),
                    &[],
                    &EditOperation::Create(EntityDraft::Function {
                        schema: name(SCHEMAS[function_spec.schema]),
                        function: function.clone(),
                    }),
                );
                if report.is_valid() {
                    accepted.push((index, function_spec.schema, function));
                }
            }
            let mut on_app_table = Vec::new();
            let mut on_other_table = Vec::new();
            for (index, trigger) in spec.triggers.iter().enumerate() {
                let reference = format!(
                    "{}.{}",
                    SCHEMAS[trigger.reference_schema], NAMES[trigger.reference_name]
                );
                let resolvable = accepted.iter().any(|(_, owner, function)| {
                    *owner == trigger.reference_schema
                        && function.name().as_str() == NAMES[trigger.reference_name]
                });
                if !resolvable {
                    continue;
                }
                let built = trigger_bound_to(
                    &format!("trg_{index}"),
                    &reference,
                    trigger.constraint.then_some("app.t"),
                );
                if trigger.on_other_table {
                    on_other_table.push(built);
                } else {
                    on_app_table.push(built);
                }
            }
            if on_app_table.is_empty() && on_other_table.is_empty() {
                return Ok(());
            }
            let original = worlds_schemas(&accepted, &on_app_table, &on_other_table);
            write_then_load(&original).map_err(|error| format!("original world: {error}"))?;

            let (_, owner, target) = &accepted[spec.pick % accepted.len()];
            let renamed = function_with_arguments(
                target.id().as_str(),
                FRESH_NAME,
                target.arguments().to_vec(),
                "SELECT 1",
            );
            let bound_before: Vec<(String, String, Option<String>)> = all_triggers(&original)
                .into_iter()
                .map(|(trigger, reference)| {
                    let bound = bound_function(&original, &reference);
                    (trigger, reference, bound)
                })
                .collect();

            let mut service = crate::editing::EditOperationService::new(original.clone(), vec![]);
            let operation = EditOperation::Update {
                target: EntityRef::new(
                    name(SCHEMAS[*owner]),
                    target.name().clone(),
                    EntityKind::Function,
                )
                .unwrap(),
                draft: EntityDraft::Function {
                    schema: name(SCHEMAS[*owner]),
                    function: renamed,
                },
            };
            if service.apply(&operation).is_err() {
                return Err("a rename to a fresh name was refused".to_string());
            }
            tally.driven += 1;
            let changed = service.schemas().to_vec();
            let after: std::collections::BTreeMap<String, String> =
                all_triggers(&changed).into_iter().collect();
            for (trigger, reference_before, bound) in &bound_before {
                let reference_after = &after[trigger];
                match bound {
                    Some(function_id) => {
                        let bound_after = bound_function(&changed, reference_after);
                        if bound_after.as_ref() != Some(function_id) {
                            return Err(format!(
                                "trigger {trigger}: {reference_before} bound {function_id}, \
                                 {reference_after} now binds {bound_after:?}"
                            ));
                        }
                        if reference_after == reference_before {
                            tally.kept_bound += 1;
                        } else {
                            tally.rewritten += 1;
                        }
                    }
                    None => {
                        tally.unbound += 1;
                        let still_resolves = reference_after.split_once('.').is_some_and(
                            |(schema_name, function_name)| {
                                changed.iter().any(|schema| {
                                    schema.name().as_str() == schema_name
                                        && schema
                                            .functions()
                                            .iter()
                                            .any(|f| f.name().as_str() == function_name)
                                })
                            },
                        );
                        if reference_after != reference_before || !still_resolves {
                            return Err(format!(
                                "trigger {trigger}: unbound {reference_before} became \
                                 {reference_after} (resolves: {still_resolves})"
                            ));
                        }
                    }
                }
            }
            write_then_load(&changed).map_err(|error| format!("renamed world: {error}"))?;
            if !service.undo() || service.schemas() != original {
                return Err("undo did not restore the exact original".to_string());
            }
            if !service.redo() || service.schemas() != changed {
                return Err("redo did not restore the exact renamed state".to_string());
            }
            Ok(())
        }

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(512))]
            #[test]
            fn renamed_function_keeps_every_trigger_bound_to_its_function(
                spec in world_strategy(),
            ) {
                let mut tally = Tally::default();
                drive_world(&spec, &mut tally)
                    .map_err(TestCaseError::fail)?;
            }
        }

        fn drive_deterministic(count: usize) -> (Tally, Vec<String>) {
            let mut runner = TestRunner::new_with_rng(
                Config::default(),
                proptest::test_runner::TestRng::deterministic_rng(
                    proptest::test_runner::RngAlgorithm::ChaCha,
                ),
            );
            let strategy = world_strategy();
            let mut tally = Tally::default();
            let mut mismatches = Vec::new();
            for _ in 0..count {
                let spec = strategy.new_tree(&mut runner).unwrap().current();
                if let Err(message) = drive_world(&spec, &mut tally) {
                    mismatches.push(message);
                }
            }
            (tally, mismatches)
        }

        #[test]
        fn fresh_name_range_has_no_mismatch_and_exercises_every_outcome() {
            let (tally, mismatches) = drive_deterministic(5000);
            assert!(mismatches.is_empty(), "{mismatches:#?}");
            assert!(tally.driven > 2500, "{tally:?}");
            assert!(tally.rewritten > 0, "{tally:?}");
            assert!(tally.kept_bound > 0, "{tally:?}");
            assert!(tally.unbound > 0, "{tally:?}");
        }
    }

    #[test]
    fn rename_function_rejects_dependent_source_code_reference_without_mutation_or_history() {
        let helper = simple_function("fn_helper", "helper", &[], "SELECT 1");
        let caller = simple_function("fn_caller", "caller", &[], "SELECT sales.helper()");
        let table = simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]);
        let original = vec![with_functions(
            &schema_with_table("sch_sales", "sales", table),
            vec![helper, caller],
        )];
        let mut service = crate::editing::EditOperationService::new(original.clone(), vec![]);
        let renamed = simple_function("fn_helper", "renamed", &[], "SELECT 1");
        let error = service
            .apply(&function_update("helper", "sales", renamed))
            .unwrap_err();
        let crate::editing::CommitError::Invalid(report) = error else {
            panic!("expected field diagnostic")
        };
        assert_eq!(
            report.diagnostics()[0].kind(),
            &crate::editing::DiagnosticKind::UnsupportedRename {
                entity: "fn_caller".into(),
                field: "sourceCode".into(),
            }
        );
        assert_eq!(service.schemas(), original);
        assert!(!service.can_undo());
    }

    #[test]
    fn update_looks_up_the_function_by_draft_entity_id_not_target_name() {
        let mut schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![
                simple_function("fn_add_int", "add", &["integer"], "SELECT 1"),
                simple_function("fn_add_text", "add", &["text"], "SELECT 2"),
            ],
            Vec::new(),
        )];
        apply_function(
            &mut schemas,
            &function_update(
                "add",
                "sales",
                simple_function("fn_add_text", "plus", &["text"], "SELECT 2"),
            ),
        )
        .unwrap();

        assert_eq!(schemas[0].functions()[0].id().as_str(), "fn_add_int");
        assert_eq!(schemas[0].functions()[0].name().as_str(), "add");
        assert_eq!(schemas[0].functions()[1].id().as_str(), "fn_add_text");
        assert_eq!(schemas[0].functions()[1].name().as_str(), "plus");
    }

    #[test]
    fn update_of_an_unknown_function_entity_id_returns_a_typed_error() {
        let original = vec![schema_with_function(
            "sch_sales",
            "sales",
            simple_function("fn_add_int", "add", &["integer"], "SELECT 1"),
        )];
        let mut schemas = original.clone();
        let err = apply_function(
            &mut schemas,
            &function_update(
                "add",
                "sales",
                simple_function("fn_missing", "add", &["bigint"], "SELECT 1"),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyFunctionError::FunctionNotFound {
                id: "fn_missing".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn function_delete_is_not_applied() {
        let original = vec![schema_with_function(
            "sch_sales",
            "sales",
            simple_function("fn_add_int", "add", &["integer"], "SELECT 1"),
        )];
        let mut schemas = original.clone();
        let err = apply_function(
            &mut schemas,
            &EditOperation::Delete(
                EntityRef::new(name("sales"), name("add"), EntityKind::Function).unwrap(),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyFunctionError::FunctionDeleteNotApplied { name: "add".into() }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn partition_draft_is_rejected_by_apply_function() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let err =
            apply_function(&mut schemas, &EditOperation::Create(partition_draft())).unwrap_err();

        assert_eq!(
            err,
            ApplyFunctionError::NotFunction {
                kind: EntityKind::Partition,
            }
        );
        assert!(schemas[0].functions().is_empty());
    }

    #[test]
    fn non_function_operations_are_rejected_by_apply_function() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let table_err = apply_function(
            &mut schemas,
            &table_create("sales", simple_table("tbl_orders", "orders", Vec::new())),
        )
        .unwrap_err();
        assert_eq!(
            table_err,
            ApplyFunctionError::NotFunction {
                kind: EntityKind::Table,
            }
        );

        let procedure_err = apply_function(
            &mut schemas,
            &procedure_create(
                "sales",
                simple_procedure("prc_refresh", "refresh", &[], "SELECT 1"),
            ),
        )
        .unwrap_err();
        assert_eq!(
            procedure_err,
            ApplyFunctionError::NotFunction {
                kind: EntityKind::Procedure,
            }
        );
        assert!(schemas[0].functions().is_empty());
        assert!(schemas[0].procedures().is_empty());
    }

    #[test]
    fn create_appends_a_procedure_to_the_owning_schema() {
        let sibling = simple_procedure("prc_refresh_int", "refresh", &["integer"], "SELECT 1");
        let mut schemas = vec![schema_with_procedure("sch_sales", "sales", sibling.clone())];
        let created = simple_procedure("prc_refresh_text", "refresh", &["text"], "SELECT 2");
        apply_procedure(&mut schemas, &procedure_create("sales", created.clone())).unwrap();

        assert_eq!(schemas[0].procedures(), &[sibling, created]);
        assert_eq!(schemas[0].tables()[0].name().as_str(), "orders");
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
        assert_eq!(schemas[0].comment(), Some("stock"));
    }

    #[test]
    fn create_first_procedure_in_an_existing_schema_is_valid() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let created = simple_procedure("prc_refresh_int", "refresh", &["integer"], "SELECT 1");
        apply_procedure(&mut schemas, &procedure_create("sales", created.clone())).unwrap();

        assert_eq!(schemas[0].procedures(), std::slice::from_ref(&created));
    }

    #[test]
    fn create_appends_procedure_overloads_with_the_same_name_and_different_ids() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let int_overload = simple_procedure("prc_refresh_int", "refresh", &["integer"], "SELECT 1");
        let text_overload = simple_procedure("prc_refresh_text", "refresh", &["text"], "SELECT 2");
        apply_procedure(
            &mut schemas,
            &procedure_create("sales", int_overload.clone()),
        )
        .unwrap();
        apply_procedure(
            &mut schemas,
            &procedure_create("sales", text_overload.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].procedures(), &[int_overload, text_overload]);
    }

    #[test]
    fn create_procedure_with_an_absent_schema_is_an_error() {
        let original = vec![empty_schema_model("sch_hr", "hr", None)];
        let mut schemas = original.clone();
        let err = apply_procedure(
            &mut schemas,
            &procedure_create(
                "sales",
                simple_procedure("prc_refresh_int", "refresh", &["integer"], "SELECT 1"),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyProcedureError::SchemaNotFound {
                name: "sales".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn update_replaces_the_procedure_by_entity_id_and_does_not_clobber_an_overload_sibling() {
        let int_overload = simple_procedure("prc_refresh_int", "refresh", &["integer"], "SELECT 1");
        let text_overload = simple_procedure("prc_refresh_text", "refresh", &["text"], "SELECT 2");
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
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![int_overload, text_overload.clone()],
        )];
        let renamed = simple_procedure("prc_refresh_int", "archive", &["integer"], "SELECT 1");
        apply_procedure(
            &mut schemas,
            &procedure_update("refresh", "sales", renamed.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].procedures(), &[renamed, text_overload]);
        assert_eq!(schemas[0].tables()[0].name().as_str(), "orders");
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
    }

    #[test]
    fn update_stores_the_procedure_source_body_as_is_without_parsing() {
        let mut schemas = vec![schema_with_procedure(
            "sch_sales",
            "sales",
            simple_procedure("prc_refresh_int", "refresh", &["integer"], "SELECT 1"),
        )];
        let body = "  CALL  /* keep this */  other($1)  \n";
        let updated = simple_procedure("prc_refresh_int", "refresh", &["integer"], body);
        apply_procedure(
            &mut schemas,
            &procedure_update("refresh", "sales", updated.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].procedures()[0].source_code().as_str(), body);
        assert_eq!(schemas[0].procedures()[0], updated);
    }

    #[test]
    fn rename_procedure_rejects_dependent_source_code_reference_without_mutation_or_history() {
        let helper = simple_procedure("prc_helper", "helper", &[], "SELECT 1");
        let caller = simple_procedure("prc_caller", "caller", &[], "CALL sales.helper()");
        let table = simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]);
        let original = vec![with_procedures(
            &schema_with_table("sch_sales", "sales", table),
            vec![helper, caller],
        )];
        let mut service = crate::editing::EditOperationService::new(original.clone(), vec![]);
        let renamed = simple_procedure("prc_helper", "renamed", &[], "SELECT 1");
        let error = service
            .apply(&procedure_update("helper", "sales", renamed))
            .unwrap_err();
        let crate::editing::CommitError::Invalid(report) = error else {
            panic!("expected field diagnostic")
        };
        assert_eq!(
            report.diagnostics()[0].kind(),
            &crate::editing::DiagnosticKind::UnsupportedRename {
                entity: "prc_caller".into(),
                field: "sourceCode".into(),
            }
        );
        assert_eq!(service.schemas(), original);
        assert!(!service.can_undo());
    }

    #[test]
    fn update_looks_up_the_procedure_by_draft_entity_id_not_target_name() {
        let mut schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![
                simple_procedure("prc_refresh_int", "refresh", &["integer"], "SELECT 1"),
                simple_procedure("prc_refresh_text", "refresh", &["text"], "SELECT 2"),
            ],
        )];
        apply_procedure(
            &mut schemas,
            &procedure_update(
                "refresh",
                "sales",
                simple_procedure("prc_refresh_text", "archive", &["text"], "SELECT 2"),
            ),
        )
        .unwrap();

        assert_eq!(schemas[0].procedures()[0].id().as_str(), "prc_refresh_int");
        assert_eq!(schemas[0].procedures()[0].name().as_str(), "refresh");
        assert_eq!(schemas[0].procedures()[1].id().as_str(), "prc_refresh_text");
        assert_eq!(schemas[0].procedures()[1].name().as_str(), "archive");
    }

    #[test]
    fn update_of_an_unknown_procedure_entity_id_returns_a_typed_error() {
        let original = vec![schema_with_procedure(
            "sch_sales",
            "sales",
            simple_procedure("prc_refresh_int", "refresh", &["integer"], "SELECT 1"),
        )];
        let mut schemas = original.clone();
        let err = apply_procedure(
            &mut schemas,
            &procedure_update(
                "refresh",
                "sales",
                simple_procedure("prc_missing", "refresh", &["bigint"], "SELECT 1"),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyProcedureError::ProcedureNotFound {
                id: "prc_missing".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn procedure_delete_is_not_applied() {
        let original = vec![schema_with_procedure(
            "sch_sales",
            "sales",
            simple_procedure("prc_refresh_int", "refresh", &["integer"], "SELECT 1"),
        )];
        let mut schemas = original.clone();
        let err = apply_procedure(
            &mut schemas,
            &EditOperation::Delete(
                EntityRef::new(name("sales"), name("refresh"), EntityKind::Procedure).unwrap(),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyProcedureError::ProcedureDeleteNotApplied {
                name: "refresh".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn partition_draft_is_rejected_by_apply_procedure() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let err =
            apply_procedure(&mut schemas, &EditOperation::Create(partition_draft())).unwrap_err();

        assert_eq!(
            err,
            ApplyProcedureError::NotProcedure {
                kind: EntityKind::Partition,
            }
        );
        assert!(schemas[0].procedures().is_empty());
    }

    #[test]
    fn non_procedure_operations_are_rejected_by_apply_procedure() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let function_err = apply_procedure(
            &mut schemas,
            &function_create(
                "sales",
                simple_function("fn_add_int", "add", &["integer"], "SELECT 1"),
            ),
        )
        .unwrap_err();
        assert_eq!(
            function_err,
            ApplyProcedureError::NotProcedure {
                kind: EntityKind::Function,
            }
        );

        let table_err = apply_procedure(
            &mut schemas,
            &table_create("sales", simple_table("tbl_orders", "orders", Vec::new())),
        )
        .unwrap_err();
        assert_eq!(
            table_err,
            ApplyProcedureError::NotProcedure {
                kind: EntityKind::Table,
            }
        );
        assert!(schemas[0].procedures().is_empty());
        assert!(schemas[0].functions().is_empty());
    }

    #[test]
    fn create_appends_a_trigger_to_the_parent_table() {
        let existing = simple_trigger("trg_orders_audit", "orders_audit");
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_triggers(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![existing.clone()],
            ),
        )];
        let added = simple_trigger("trg_orders_touch", "orders_touch");
        apply_trigger(
            &mut schemas,
            &trigger_create("sales", "orders", added.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].tables()[0].triggers(), &[existing, added]);
        assert_eq!(schemas[0].tables()[0].columns()[0].name().as_str(), "id");
        assert_eq!(schemas[0].tables()[0].comment(), Some("kept"));
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
    }

    #[test]
    fn create_first_trigger_on_an_existing_table_is_valid() {
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]),
        )];
        let created = simple_trigger("trg_orders_audit", "orders_audit");
        apply_trigger(
            &mut schemas,
            &trigger_create("sales", "orders", created.clone()),
        )
        .unwrap();

        assert_eq!(
            schemas[0].tables()[0].triggers(),
            std::slice::from_ref(&created)
        );
    }

    #[test]
    fn create_trigger_with_an_absent_schema_is_an_error() {
        let original = vec![empty_schema_model("sch_hr", "hr", None)];
        let mut schemas = original.clone();
        let err = apply_trigger(
            &mut schemas,
            &trigger_create(
                "sales",
                "orders",
                simple_trigger("trg_orders_audit", "orders_audit"),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyTriggerError::SchemaNotFound {
                name: "sales".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn create_trigger_with_an_absent_parent_table_is_an_error() {
        let original = vec![empty_schema_model("sch_sales", "sales", None)];
        let mut schemas = original.clone();
        let err = apply_trigger(
            &mut schemas,
            &trigger_create(
                "sales",
                "orders",
                simple_trigger("trg_orders_audit", "orders_audit"),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyTriggerError::ParentTableNotFound {
                schema: "sales".into(),
                name: "orders".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn update_replaces_the_trigger_by_entity_id_and_preserves_siblings() {
        let audit = simple_trigger("trg_orders_audit", "orders_audit");
        let touch = simple_trigger("trg_orders_touch", "orders_touch");
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_triggers(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![audit.clone(), touch],
            ),
        )];
        let renamed = simple_trigger("trg_orders_touch", "orders_touched");
        apply_trigger(
            &mut schemas,
            &trigger_update("orders_touch", "sales", "orders", renamed.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].tables()[0].triggers(), &[audit, renamed]);
        assert_eq!(schemas[0].tables()[0].columns()[0].name().as_str(), "id");
        assert_eq!(schemas[0].tables()[0].comment(), Some("kept"));
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
    }

    #[test]
    fn update_looks_up_the_trigger_by_draft_entity_id_not_target_name() {
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_triggers(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![
                    simple_trigger("trg_orders_audit", "orders_audit"),
                    simple_trigger("trg_orders_touch", "orders_touch"),
                ],
            ),
        )];
        apply_trigger(
            &mut schemas,
            &trigger_update(
                "orders_audit",
                "sales",
                "orders",
                simple_trigger("trg_orders_touch", "orders_touched"),
            ),
        )
        .unwrap();

        assert_eq!(
            schemas[0].tables()[0].triggers()[0].id().as_str(),
            "trg_orders_audit"
        );
        assert_eq!(
            schemas[0].tables()[0].triggers()[0].name().as_str(),
            "orders_audit"
        );
        assert_eq!(
            schemas[0].tables()[0].triggers()[1].id().as_str(),
            "trg_orders_touch"
        );
        assert_eq!(
            schemas[0].tables()[0].triggers()[1].name().as_str(),
            "orders_touched"
        );
    }

    #[test]
    fn update_of_an_unknown_trigger_entity_id_returns_a_typed_error() {
        let original = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_triggers(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![simple_trigger("trg_orders_audit", "orders_audit")],
            ),
        )];
        let mut schemas = original.clone();
        let err = apply_trigger(
            &mut schemas,
            &trigger_update(
                "orders_audit",
                "sales",
                "orders",
                simple_trigger("trg_missing", "orders_missing"),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyTriggerError::TriggerNotFound {
                id: "trg_missing".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn trigger_delete_is_not_applied() {
        let original = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_triggers(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![simple_trigger("trg_orders_audit", "orders_audit")],
            ),
        )];
        let mut schemas = original.clone();
        let err = apply_trigger(
            &mut schemas,
            &EditOperation::Delete(
                EntityRef::with_parent_table(
                    name("sales"),
                    name("orders"),
                    name("orders_audit"),
                    EntityKind::Trigger,
                )
                .unwrap(),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyTriggerError::TriggerDeleteNotApplied {
                name: "orders_audit".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn partition_draft_is_rejected_by_apply_trigger() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let err =
            apply_trigger(&mut schemas, &EditOperation::Create(partition_draft())).unwrap_err();

        assert_eq!(
            err,
            ApplyTriggerError::NotTrigger {
                kind: EntityKind::Partition,
            }
        );
    }

    #[test]
    fn non_trigger_operations_are_rejected_by_apply_trigger() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let table_err = apply_trigger(
            &mut schemas,
            &table_create("sales", simple_table("tbl_orders", "orders", Vec::new())),
        )
        .unwrap_err();
        assert_eq!(
            table_err,
            ApplyTriggerError::NotTrigger {
                kind: EntityKind::Table,
            }
        );

        let function_err = apply_trigger(
            &mut schemas,
            &function_create(
                "sales",
                simple_function("fn_add_int", "add", &["integer"], "SELECT 1"),
            ),
        )
        .unwrap_err();
        assert_eq!(
            function_err,
            ApplyTriggerError::NotTrigger {
                kind: EntityKind::Function,
            }
        );
        assert!(schemas[0].tables().is_empty());
    }

    fn simple_sequence(sequence_id: &str, sequence_name: &str, owned_by: Option<&str>) -> Sequence {
        Sequence::new(
            id(sequence_id),
            name(sequence_name),
            data_type("bigint"),
            false,
            1,
            1,
            1,
            i64::MAX,
            1,
            false,
            owned_by.map(|qualified| Reference::new(qualified, false).unwrap()),
            Some("kept".into()),
        )
    }

    fn simple_enum_type(enum_id: &str, enum_name: &str, values: &[&str]) -> EnumType {
        EnumType::new(
            id(enum_id),
            name(enum_name),
            values.iter().map(|value| (*value).to_string()).collect(),
            Some("kept".into()),
        )
    }

    fn simple_domain(
        domain_id: &str,
        domain_name: &str,
        checks: Vec<DomainCheckConstraint>,
    ) -> DomainType {
        DomainType::new(
            id(domain_id),
            name(domain_name),
            data_type("text"),
            None,
            false,
            None,
            checks,
            Some("kept".into()),
        )
    }

    fn simple_composite(
        composite_id: &str,
        composite_name: &str,
        attributes: Vec<CompositeAttribute>,
    ) -> CompositeType {
        CompositeType::new(
            id(composite_id),
            name(composite_name),
            attributes,
            Some("kept".into()),
        )
    }

    fn schema_with_sequence(schema_id: &str, schema_name: &str, sequence: Sequence) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            Some("stock".into()),
            vec![sequence],
            vec![EnumType::new(
                id("enum_status"),
                name("status"),
                vec!["open".into(), "closed".into()],
                None,
            )],
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    fn schema_with_enum(schema_id: &str, schema_name: &str, enum_type: EnumType) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            Some("stock".into()),
            vec![simple_sequence("seq_orders", "orders_id_seq", None)],
            vec![enum_type],
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    fn schema_with_domain(
        schema_id: &str,
        schema_name: &str,
        domain_type: DomainType,
    ) -> SchemaModel {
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
            vec![domain_type],
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    fn schema_with_composite(
        schema_id: &str,
        schema_name: &str,
        composite_type: CompositeType,
    ) -> SchemaModel {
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
            vec![composite_type],
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    fn sequence_create(schema: &str, sequence: Sequence) -> EditOperation {
        EditOperation::Create(EntityDraft::Sequence {
            schema: name(schema),
            sequence,
        })
    }

    fn sequence_update(target_name: &str, schema: &str, sequence: Sequence) -> EditOperation {
        EditOperation::Update {
            target: EntityRef::new(name(schema), name(target_name), EntityKind::Sequence).unwrap(),
            draft: EntityDraft::Sequence {
                schema: name(schema),
                sequence,
            },
        }
    }

    fn enum_create(schema: &str, enum_type: EnumType) -> EditOperation {
        EditOperation::Create(EntityDraft::Enum {
            schema: name(schema),
            enum_type,
        })
    }

    fn enum_update(target_name: &str, schema: &str, enum_type: EnumType) -> EditOperation {
        EditOperation::Update {
            target: EntityRef::new(name(schema), name(target_name), EntityKind::Enum).unwrap(),
            draft: EntityDraft::Enum {
                schema: name(schema),
                enum_type,
            },
        }
    }

    fn domain_create(schema: &str, domain_type: DomainType) -> EditOperation {
        EditOperation::Create(EntityDraft::Domain {
            schema: name(schema),
            domain_type,
        })
    }

    fn domain_update(target_name: &str, schema: &str, domain_type: DomainType) -> EditOperation {
        EditOperation::Update {
            target: EntityRef::new(name(schema), name(target_name), EntityKind::Domain).unwrap(),
            draft: EntityDraft::Domain {
                schema: name(schema),
                domain_type,
            },
        }
    }

    fn composite_create(schema: &str, composite_type: CompositeType) -> EditOperation {
        EditOperation::Create(EntityDraft::Composite {
            schema: name(schema),
            composite_type,
        })
    }

    fn composite_update(
        target_name: &str,
        schema: &str,
        composite_type: CompositeType,
    ) -> EditOperation {
        EditOperation::Update {
            target: EntityRef::new(name(schema), name(target_name), EntityKind::Composite).unwrap(),
            draft: EntityDraft::Composite {
                schema: name(schema),
                composite_type,
            },
        }
    }

    #[test]
    fn create_appends_a_sequence_to_the_owning_schema() {
        let sibling = simple_sequence("seq_invoice", "invoice_seq", None);
        let mut schemas = vec![schema_with_sequence("sch_sales", "sales", sibling.clone())];
        let created = simple_sequence("seq_orders", "orders_id_seq", Some("sales.orders.id"));
        apply_sequence(&mut schemas, &sequence_create("sales", created.clone())).unwrap();

        assert_eq!(schemas[0].sequences(), &[sibling, created]);
        assert_eq!(schemas[0].tables()[0].name().as_str(), "orders");
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
        assert_eq!(schemas[0].comment(), Some("stock"));
    }

    #[test]
    fn create_first_sequence_in_an_existing_schema_is_valid() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let created = simple_sequence("seq_invoice", "invoice_seq", None);
        apply_sequence(&mut schemas, &sequence_create("sales", created.clone())).unwrap();

        assert_eq!(schemas[0].sequences(), std::slice::from_ref(&created));
    }

    #[test]
    fn create_sequence_with_an_absent_schema_is_an_error() {
        let original = vec![empty_schema_model("sch_hr", "hr", None)];
        let mut schemas = original.clone();
        let err = apply_sequence(
            &mut schemas,
            &sequence_create("sales", simple_sequence("seq_invoice", "invoice_seq", None)),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplySequenceError::SchemaNotFound {
                name: "sales".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn update_replaces_the_sequence_by_entity_id_and_preserves_siblings() {
        let invoice = simple_sequence("seq_invoice", "invoice_seq", None);
        let orders = simple_sequence("seq_orders", "orders_id_seq", None);
        let mut schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            Some("stock".into()),
            vec![invoice, orders.clone()],
            vec![EnumType::new(
                id("enum_status"),
                name("status"),
                vec!["open".into(), "closed".into()],
                None,
            )],
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        let renamed = simple_sequence("seq_invoice", "invoice_numbers", None);
        apply_sequence(
            &mut schemas,
            &sequence_update("invoice_seq", "sales", renamed.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].sequences(), &[renamed, orders]);
        assert_eq!(schemas[0].tables()[0].name().as_str(), "orders");
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
        assert_eq!(schemas[0].name().as_str(), "sales");
    }

    #[test]
    fn rename_sequence_rejects_dependent_nextval_default_without_mutation_or_history() {
        let column = Column::new(
            id("col_id"),
            name("id"),
            data_type("integer"),
            None,
            false,
            ColumnGenerationRule::DefaultExpression("nextval('sales.seq'::regclass)".into()),
            None,
        );
        let table = simple_table("tbl_orders", "orders", vec![column]);
        let original = vec![with_sequences(
            &schema_with_table("sch_sales", "sales", table),
            vec![simple_sequence("seq_id", "seq", None)],
        )];
        let mut service = crate::editing::EditOperationService::new(original.clone(), vec![]);
        let renamed = simple_sequence("seq_id", "renamed", None);
        let error = service
            .apply(&sequence_update("seq", "sales", renamed))
            .unwrap_err();
        let crate::editing::CommitError::Invalid(report) = error else {
            panic!("expected field diagnostic")
        };
        assert_eq!(
            report.diagnostics()[0].kind(),
            &crate::editing::DiagnosticKind::UnsupportedRename {
                entity: "col_id".into(),
                field: "defaultExpression".into(),
            }
        );
        assert_eq!(service.schemas(), original);
        assert!(!service.can_undo());
    }

    #[test]
    fn update_looks_up_the_sequence_by_draft_entity_id_not_target_name() {
        let mut schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![
                simple_sequence("seq_invoice", "invoice_seq", None),
                simple_sequence("seq_orders", "orders_id_seq", None),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        apply_sequence(
            &mut schemas,
            &sequence_update(
                "invoice_seq",
                "sales",
                simple_sequence("seq_orders", "order_numbers", None),
            ),
        )
        .unwrap();

        assert_eq!(schemas[0].sequences()[0].id().as_str(), "seq_invoice");
        assert_eq!(schemas[0].sequences()[0].name().as_str(), "invoice_seq");
        assert_eq!(schemas[0].sequences()[1].id().as_str(), "seq_orders");
        assert_eq!(schemas[0].sequences()[1].name().as_str(), "order_numbers");
    }

    #[test]
    fn update_does_not_rewrite_sequence_owned_by() {
        let original = simple_sequence("seq_invoice", "invoice_seq", Some("sales.orders.id"));
        let mut schemas = vec![schema_with_sequence("sch_sales", "sales", original)];
        let renamed = simple_sequence("seq_invoice", "invoice_numbers", Some("sales.orders.id"));
        apply_sequence(
            &mut schemas,
            &sequence_update("invoice_seq", "sales", renamed.clone()),
        )
        .unwrap();

        assert_eq!(
            schemas[0].sequences()[0]
                .owned_by()
                .map(Reference::qualified_name),
            Some("sales.orders.id")
        );
        assert_eq!(schemas[0].sequences()[0], renamed);
    }

    #[test]
    fn update_of_an_unknown_sequence_entity_id_returns_a_typed_error() {
        let original = vec![schema_with_sequence(
            "sch_sales",
            "sales",
            simple_sequence("seq_invoice", "invoice_seq", None),
        )];
        let mut schemas = original.clone();
        let err = apply_sequence(
            &mut schemas,
            &sequence_update(
                "invoice_seq",
                "sales",
                simple_sequence("seq_missing", "missing_seq", None),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplySequenceError::SequenceNotFound {
                id: "seq_missing".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn sequence_delete_is_not_applied() {
        let original = vec![schema_with_sequence(
            "sch_sales",
            "sales",
            simple_sequence("seq_invoice", "invoice_seq", None),
        )];
        let mut schemas = original.clone();
        let err = apply_sequence(
            &mut schemas,
            &EditOperation::Delete(
                EntityRef::new(name("sales"), name("invoice_seq"), EntityKind::Sequence).unwrap(),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplySequenceError::SequenceDeleteNotApplied {
                name: "invoice_seq".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn partition_draft_is_rejected_by_apply_sequence() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let err =
            apply_sequence(&mut schemas, &EditOperation::Create(partition_draft())).unwrap_err();

        assert_eq!(
            err,
            ApplySequenceError::NotSequence {
                kind: EntityKind::Partition,
            }
        );
        assert!(schemas[0].sequences().is_empty());
    }

    #[test]
    fn non_sequence_operations_are_rejected_by_apply_sequence() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let table_err = apply_sequence(
            &mut schemas,
            &table_create("sales", simple_table("tbl_orders", "orders", Vec::new())),
        )
        .unwrap_err();
        assert_eq!(
            table_err,
            ApplySequenceError::NotSequence {
                kind: EntityKind::Table,
            }
        );

        let enum_err = apply_sequence(
            &mut schemas,
            &enum_create(
                "sales",
                simple_enum_type("enm_status", "status", &["open", "closed"]),
            ),
        )
        .unwrap_err();
        assert_eq!(
            enum_err,
            ApplySequenceError::NotSequence {
                kind: EntityKind::Enum,
            }
        );
        assert!(schemas[0].sequences().is_empty());
        assert!(schemas[0].enum_types().is_empty());
    }

    #[test]
    fn create_appends_an_enum_to_the_owning_schema() {
        let sibling = simple_enum_type("enm_priority", "priority", &["low", "high"]);
        let mut schemas = vec![schema_with_enum("sch_sales", "sales", sibling.clone())];
        let created = simple_enum_type("enm_status", "status", &["open", "closed"]);
        apply_enum(&mut schemas, &enum_create("sales", created.clone())).unwrap();

        assert_eq!(schemas[0].enum_types(), &[sibling, created]);
        assert_eq!(schemas[0].tables()[0].name().as_str(), "orders");
        assert_eq!(schemas[0].sequences()[0].name().as_str(), "orders_id_seq");
        assert_eq!(schemas[0].comment(), Some("stock"));
    }

    #[test]
    fn create_first_enum_in_an_existing_schema_is_valid() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let created = simple_enum_type("enm_status", "status", &["open", "closed"]);
        apply_enum(&mut schemas, &enum_create("sales", created.clone())).unwrap();

        assert_eq!(schemas[0].enum_types(), std::slice::from_ref(&created));
    }

    #[test]
    fn create_enum_with_an_absent_schema_is_an_error() {
        let original = vec![empty_schema_model("sch_hr", "hr", None)];
        let mut schemas = original.clone();
        let err = apply_enum(
            &mut schemas,
            &enum_create(
                "sales",
                simple_enum_type("enm_status", "status", &["open", "closed"]),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyEnumError::SchemaNotFound {
                name: "sales".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn update_replaces_the_enum_by_entity_id_and_preserves_siblings() {
        let priority = simple_enum_type("enm_priority", "priority", &["low", "high"]);
        let status = simple_enum_type("enm_status", "status", &["open", "closed"]);
        let mut schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            Some("stock".into()),
            vec![simple_sequence("seq_orders", "orders_id_seq", None)],
            vec![priority, status.clone()],
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        let renamed = simple_enum_type("enm_priority", "urgency", &["low", "high"]);
        apply_enum(
            &mut schemas,
            &enum_update("priority", "sales", renamed.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].enum_types(), &[renamed, status]);
        assert_eq!(schemas[0].tables()[0].name().as_str(), "orders");
        assert_eq!(schemas[0].sequences()[0].name().as_str(), "orders_id_seq");
    }

    #[test]
    fn update_preserves_enum_value_order_as_the_draft_carries_it() {
        let mut schemas = vec![schema_with_enum(
            "sch_sales",
            "sales",
            simple_enum_type("enm_status", "status", &["open", "closed"]),
        )];
        let updated = simple_enum_type("enm_status", "status", &["draft", "open", "closed"]);
        apply_enum(
            &mut schemas,
            &enum_update("status", "sales", updated.clone()),
        )
        .unwrap();

        assert_eq!(
            schemas[0].enum_types()[0].values(),
            ["draft", "open", "closed"]
        );
        assert_eq!(schemas[0].enum_types()[0], updated);
    }

    #[test]
    fn rename_enum_rejects_dependent_column_data_type_without_mutation_or_history() {
        let enum_type = simple_enum_type("enm_status", "status", &["open", "closed"]);
        let column = Column::new(
            id("col_status"),
            name("status"),
            data_type("sales.status"),
            None,
            false,
            ColumnGenerationRule::None,
            None,
        );
        let table = simple_table("tbl_orders", "orders", vec![column]);
        let original = vec![with_tables(
            &schema_with_enum("sch_sales", "sales", enum_type),
            vec![table],
        )];
        let mut service = crate::editing::EditOperationService::new(original.clone(), vec![]);
        let renamed = simple_enum_type("enm_status", "renamed", &["open", "closed"]);
        let error = service
            .apply(&enum_update("status", "sales", renamed))
            .unwrap_err();
        let crate::editing::CommitError::Invalid(report) = error else {
            panic!("expected field diagnostic")
        };
        assert_eq!(
            report.diagnostics()[0].kind(),
            &crate::editing::DiagnosticKind::UnsupportedRename {
                entity: "col_status".into(),
                field: "dataType".into(),
            }
        );
        assert_eq!(service.schemas(), original);
        assert!(!service.can_undo());
    }

    #[test]
    fn update_looks_up_the_enum_by_draft_entity_id_not_target_name() {
        let mut schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            Vec::new(),
            vec![
                simple_enum_type("enm_priority", "priority", &["low", "high"]),
                simple_enum_type("enm_status", "status", &["open", "closed"]),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        apply_enum(
            &mut schemas,
            &enum_update(
                "priority",
                "sales",
                simple_enum_type("enm_status", "lifecycle", &["open", "closed"]),
            ),
        )
        .unwrap();

        assert_eq!(schemas[0].enum_types()[0].id().as_str(), "enm_priority");
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "priority");
        assert_eq!(schemas[0].enum_types()[1].id().as_str(), "enm_status");
        assert_eq!(schemas[0].enum_types()[1].name().as_str(), "lifecycle");
    }

    #[test]
    fn update_of_an_unknown_enum_entity_id_returns_a_typed_error() {
        let original = vec![schema_with_enum(
            "sch_sales",
            "sales",
            simple_enum_type("enm_status", "status", &["open", "closed"]),
        )];
        let mut schemas = original.clone();
        let err = apply_enum(
            &mut schemas,
            &enum_update(
                "status",
                "sales",
                simple_enum_type("enm_missing", "missing", &["x"]),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyEnumError::EnumNotFound {
                id: "enm_missing".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn enum_delete_is_not_applied() {
        let original = vec![schema_with_enum(
            "sch_sales",
            "sales",
            simple_enum_type("enm_status", "status", &["open", "closed"]),
        )];
        let mut schemas = original.clone();
        let err = apply_enum(
            &mut schemas,
            &EditOperation::Delete(
                EntityRef::new(name("sales"), name("status"), EntityKind::Enum).unwrap(),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyEnumError::EnumDeleteNotApplied {
                name: "status".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn partition_draft_is_rejected_by_apply_enum() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let err = apply_enum(&mut schemas, &EditOperation::Create(partition_draft())).unwrap_err();

        assert_eq!(
            err,
            ApplyEnumError::NotEnum {
                kind: EntityKind::Partition,
            }
        );
        assert!(schemas[0].enum_types().is_empty());
    }

    #[test]
    fn non_enum_operations_are_rejected_by_apply_enum() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let sequence_err = apply_enum(
            &mut schemas,
            &sequence_create("sales", simple_sequence("seq_invoice", "invoice_seq", None)),
        )
        .unwrap_err();
        assert_eq!(
            sequence_err,
            ApplyEnumError::NotEnum {
                kind: EntityKind::Sequence,
            }
        );
        assert!(schemas[0].enum_types().is_empty());
        assert!(schemas[0].sequences().is_empty());
    }

    #[test]
    fn create_appends_a_domain_to_the_owning_schema() {
        let sibling = simple_domain("dom_phone", "phone", Vec::new());
        let mut schemas = vec![schema_with_domain("sch_sales", "sales", sibling.clone())];
        let created = simple_domain(
            "dom_email",
            "email",
            vec![DomainCheckConstraint::new(None, "VALUE <> ''", false)],
        );
        apply_domain(&mut schemas, &domain_create("sales", created.clone())).unwrap();

        assert_eq!(schemas[0].domain_types(), &[sibling, created]);
        assert_eq!(schemas[0].tables()[0].name().as_str(), "orders");
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
        assert_eq!(schemas[0].comment(), Some("stock"));
    }

    #[test]
    fn create_first_domain_in_an_existing_schema_is_valid() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let created = simple_domain("dom_email", "email", Vec::new());
        apply_domain(&mut schemas, &domain_create("sales", created.clone())).unwrap();

        assert_eq!(schemas[0].domain_types(), std::slice::from_ref(&created));
    }

    #[test]
    fn create_domain_with_an_absent_schema_is_an_error() {
        let original = vec![empty_schema_model("sch_hr", "hr", None)];
        let mut schemas = original.clone();
        let err = apply_domain(
            &mut schemas,
            &domain_create("sales", simple_domain("dom_email", "email", Vec::new())),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyDomainError::SchemaNotFound {
                name: "sales".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn update_replaces_the_domain_by_entity_id_and_preserves_siblings() {
        let phone = simple_domain("dom_phone", "phone", Vec::new());
        let email = simple_domain("dom_email", "email", Vec::new());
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
            vec![phone, email.clone()],
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        let renamed = simple_domain("dom_phone", "phone_number", Vec::new());
        apply_domain(
            &mut schemas,
            &domain_update("phone", "sales", renamed.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].domain_types(), &[renamed, email]);
        assert_eq!(schemas[0].tables()[0].name().as_str(), "orders");
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
    }

    #[test]
    fn update_keeps_domain_check_constraints_as_the_draft_carries_them() {
        let mut schemas = vec![schema_with_domain(
            "sch_sales",
            "sales",
            simple_domain("dom_email", "email", Vec::new()),
        )];
        let expression = "  VALUE  ~  /* keep this */  '^[^@]+@[^@]+$'  ";
        let updated = simple_domain(
            "dom_email",
            "email",
            vec![DomainCheckConstraint::new(
                Some(name("email_check")),
                expression,
                true,
            )],
        );
        apply_domain(
            &mut schemas,
            &domain_update("email", "sales", updated.clone()),
        )
        .unwrap();

        assert_eq!(
            schemas[0].domain_types()[0].check_constraints()[0].expression(),
            expression
        );
        assert!(schemas[0].domain_types()[0].check_constraints()[0].not_valid());
        assert_eq!(
            schemas[0].domain_types()[0].check_constraints()[0]
                .name()
                .map(ObjectName::as_str),
            Some("email_check")
        );
        assert_eq!(schemas[0].domain_types()[0], updated);
    }

    #[test]
    fn rename_domain_rejects_dependent_column_data_type_without_mutation_or_history() {
        let domain_type = simple_domain("dom_email", "email", Vec::new());
        let column = Column::new(
            id("col_contact"),
            name("contact"),
            data_type("sales.email"),
            None,
            false,
            ColumnGenerationRule::None,
            None,
        );
        let table = simple_table("tbl_orders", "orders", vec![column]);
        let original = vec![with_tables(
            &schema_with_domain("sch_sales", "sales", domain_type),
            vec![table],
        )];
        let mut service = crate::editing::EditOperationService::new(original.clone(), vec![]);
        let renamed = simple_domain("dom_email", "renamed", Vec::new());
        let error = service
            .apply(&domain_update("email", "sales", renamed))
            .unwrap_err();
        let crate::editing::CommitError::Invalid(report) = error else {
            panic!("expected field diagnostic")
        };
        assert_eq!(
            report.diagnostics()[0].kind(),
            &crate::editing::DiagnosticKind::UnsupportedRename {
                entity: "col_contact".into(),
                field: "dataType".into(),
            }
        );
        assert_eq!(service.schemas(), original);
        assert!(!service.can_undo());
    }

    #[test]
    fn update_looks_up_the_domain_by_draft_entity_id_not_target_name() {
        let mut schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            Vec::new(),
            Vec::new(),
            vec![
                simple_domain("dom_phone", "phone", Vec::new()),
                simple_domain("dom_email", "email", Vec::new()),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        apply_domain(
            &mut schemas,
            &domain_update(
                "phone",
                "sales",
                simple_domain("dom_email", "email_address", Vec::new()),
            ),
        )
        .unwrap();

        assert_eq!(schemas[0].domain_types()[0].id().as_str(), "dom_phone");
        assert_eq!(schemas[0].domain_types()[0].name().as_str(), "phone");
        assert_eq!(schemas[0].domain_types()[1].id().as_str(), "dom_email");
        assert_eq!(
            schemas[0].domain_types()[1].name().as_str(),
            "email_address"
        );
    }

    #[test]
    fn update_of_an_unknown_domain_entity_id_returns_a_typed_error() {
        let original = vec![schema_with_domain(
            "sch_sales",
            "sales",
            simple_domain("dom_email", "email", Vec::new()),
        )];
        let mut schemas = original.clone();
        let err = apply_domain(
            &mut schemas,
            &domain_update(
                "email",
                "sales",
                simple_domain("dom_missing", "missing", Vec::new()),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyDomainError::DomainNotFound {
                id: "dom_missing".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn domain_delete_is_not_applied() {
        let original = vec![schema_with_domain(
            "sch_sales",
            "sales",
            simple_domain("dom_email", "email", Vec::new()),
        )];
        let mut schemas = original.clone();
        let err = apply_domain(
            &mut schemas,
            &EditOperation::Delete(
                EntityRef::new(name("sales"), name("email"), EntityKind::Domain).unwrap(),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyDomainError::DomainDeleteNotApplied {
                name: "email".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn partition_draft_is_rejected_by_apply_domain() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let err =
            apply_domain(&mut schemas, &EditOperation::Create(partition_draft())).unwrap_err();

        assert_eq!(
            err,
            ApplyDomainError::NotDomain {
                kind: EntityKind::Partition,
            }
        );
        assert!(schemas[0].domain_types().is_empty());
    }

    #[test]
    fn non_domain_operations_are_rejected_by_apply_domain() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let composite_err = apply_domain(
            &mut schemas,
            &composite_create(
                "sales",
                simple_composite("cmp_address", "address", Vec::new()),
            ),
        )
        .unwrap_err();
        assert_eq!(
            composite_err,
            ApplyDomainError::NotDomain {
                kind: EntityKind::Composite,
            }
        );
        assert!(schemas[0].domain_types().is_empty());
        assert!(schemas[0].composite_types().is_empty());
    }

    #[test]
    fn create_appends_a_composite_to_the_owning_schema() {
        let sibling = simple_composite(
            "cmp_point",
            "point",
            vec![CompositeAttribute::new(
                name("x"),
                data_type("integer"),
                None,
                None,
            )],
        );
        let mut schemas = vec![schema_with_composite("sch_sales", "sales", sibling.clone())];
        let created = simple_composite(
            "cmp_address",
            "address",
            vec![CompositeAttribute::new(
                name("city"),
                data_type("text"),
                None,
                None,
            )],
        );
        apply_composite(&mut schemas, &composite_create("sales", created.clone())).unwrap();

        assert_eq!(schemas[0].composite_types(), &[sibling, created]);
        assert_eq!(schemas[0].tables()[0].name().as_str(), "orders");
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
        assert_eq!(schemas[0].comment(), Some("stock"));
    }

    #[test]
    fn create_first_composite_in_an_existing_schema_is_valid() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let created = simple_composite("cmp_address", "address", Vec::new());
        apply_composite(&mut schemas, &composite_create("sales", created.clone())).unwrap();

        assert_eq!(schemas[0].composite_types(), std::slice::from_ref(&created));
    }

    #[test]
    fn create_composite_with_an_absent_schema_is_an_error() {
        let original = vec![empty_schema_model("sch_hr", "hr", None)];
        let mut schemas = original.clone();
        let err = apply_composite(
            &mut schemas,
            &composite_create(
                "sales",
                simple_composite("cmp_address", "address", Vec::new()),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyCompositeError::SchemaNotFound {
                name: "sales".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn update_replaces_the_composite_by_entity_id_and_preserves_siblings() {
        let point = simple_composite(
            "cmp_point",
            "point",
            vec![CompositeAttribute::new(
                name("x"),
                data_type("integer"),
                None,
                None,
            )],
        );
        let address = simple_composite("cmp_address", "address", Vec::new());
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
            vec![point, address.clone()],
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        let renamed = simple_composite(
            "cmp_point",
            "coord",
            vec![CompositeAttribute::new(
                name("x"),
                data_type("integer"),
                None,
                None,
            )],
        );
        apply_composite(
            &mut schemas,
            &composite_update("point", "sales", renamed.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].composite_types(), &[renamed, address]);
        assert_eq!(schemas[0].tables()[0].name().as_str(), "orders");
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
    }

    #[test]
    fn update_keeps_composite_attributes_as_the_draft_carries_them() {
        let mut schemas = vec![schema_with_composite(
            "sch_sales",
            "sales",
            simple_composite(
                "cmp_address",
                "address",
                vec![CompositeAttribute::new(
                    name("city"),
                    data_type("text"),
                    None,
                    None,
                )],
            ),
        )];
        let updated = simple_composite(
            "cmp_address",
            "address",
            vec![
                CompositeAttribute::new(
                    name("street"),
                    data_type("text"),
                    Some("en_US.utf8".into()),
                    Some("line 1".into()),
                ),
                CompositeAttribute::new(name("city"), data_type("text"), None, None),
            ],
        );
        apply_composite(
            &mut schemas,
            &composite_update("address", "sales", updated.clone()),
        )
        .unwrap();

        assert_eq!(
            schemas[0].composite_types()[0].attributes()[0]
                .name()
                .as_str(),
            "street"
        );
        assert_eq!(
            schemas[0].composite_types()[0].attributes()[0].collation(),
            Some("en_US.utf8")
        );
        assert_eq!(
            schemas[0].composite_types()[0].attributes()[0].comment(),
            Some("line 1")
        );
        assert_eq!(schemas[0].composite_types()[0], updated);
    }

    #[test]
    fn rename_composite_rejects_dependent_column_data_type_without_mutation_or_history() {
        let composite_type = simple_composite(
            "cmp_address",
            "address",
            vec![CompositeAttribute::new(
                name("city"),
                data_type("text"),
                None,
                None,
            )],
        );
        let column = Column::new(
            id("col_shipping"),
            name("shipping"),
            data_type("sales.address"),
            None,
            false,
            ColumnGenerationRule::None,
            None,
        );
        let table = simple_table("tbl_orders", "orders", vec![column]);
        let original = vec![with_tables(
            &schema_with_composite("sch_sales", "sales", composite_type),
            vec![table],
        )];
        let mut service = crate::editing::EditOperationService::new(original.clone(), vec![]);
        let renamed = simple_composite(
            "cmp_address",
            "renamed",
            vec![CompositeAttribute::new(
                name("city"),
                data_type("text"),
                None,
                None,
            )],
        );
        let error = service
            .apply(&composite_update("address", "sales", renamed))
            .unwrap_err();
        let crate::editing::CommitError::Invalid(report) = error else {
            panic!("expected field diagnostic")
        };
        assert_eq!(
            report.diagnostics()[0].kind(),
            &crate::editing::DiagnosticKind::UnsupportedRename {
                entity: "col_shipping".into(),
                field: "dataType".into(),
            }
        );
        assert_eq!(service.schemas(), original);
        assert!(!service.can_undo());
    }

    #[test]
    fn update_looks_up_the_composite_by_draft_entity_id_not_target_name() {
        let mut schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![
                simple_composite("cmp_point", "point", Vec::new()),
                simple_composite("cmp_address", "address", Vec::new()),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        apply_composite(
            &mut schemas,
            &composite_update(
                "point",
                "sales",
                simple_composite("cmp_address", "postal_address", Vec::new()),
            ),
        )
        .unwrap();

        assert_eq!(schemas[0].composite_types()[0].id().as_str(), "cmp_point");
        assert_eq!(schemas[0].composite_types()[0].name().as_str(), "point");
        assert_eq!(schemas[0].composite_types()[1].id().as_str(), "cmp_address");
        assert_eq!(
            schemas[0].composite_types()[1].name().as_str(),
            "postal_address"
        );
    }

    #[test]
    fn update_of_an_unknown_composite_entity_id_returns_a_typed_error() {
        let original = vec![schema_with_composite(
            "sch_sales",
            "sales",
            simple_composite("cmp_address", "address", Vec::new()),
        )];
        let mut schemas = original.clone();
        let err = apply_composite(
            &mut schemas,
            &composite_update(
                "address",
                "sales",
                simple_composite("cmp_missing", "missing", Vec::new()),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyCompositeError::CompositeNotFound {
                id: "cmp_missing".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn composite_delete_is_not_applied() {
        let original = vec![schema_with_composite(
            "sch_sales",
            "sales",
            simple_composite("cmp_address", "address", Vec::new()),
        )];
        let mut schemas = original.clone();
        let err = apply_composite(
            &mut schemas,
            &EditOperation::Delete(
                EntityRef::new(name("sales"), name("address"), EntityKind::Composite).unwrap(),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyCompositeError::CompositeDeleteNotApplied {
                name: "address".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn partition_draft_is_rejected_by_apply_composite() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let err =
            apply_composite(&mut schemas, &EditOperation::Create(partition_draft())).unwrap_err();

        assert_eq!(
            err,
            ApplyCompositeError::NotComposite {
                kind: EntityKind::Partition,
            }
        );
        assert!(schemas[0].composite_types().is_empty());
    }

    #[test]
    fn non_composite_operations_are_rejected_by_apply_composite() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let domain_err = apply_composite(
            &mut schemas,
            &domain_create("sales", simple_domain("dom_email", "email", Vec::new())),
        )
        .unwrap_err();
        assert_eq!(
            domain_err,
            ApplyCompositeError::NotComposite {
                kind: EntityKind::Domain,
            }
        );
        assert!(schemas[0].composite_types().is_empty());
        assert!(schemas[0].domain_types().is_empty());
    }

    fn simple_extension(extension_id: &str, extension_name: &str, version: &str) -> Extension {
        Extension::new(
            id(extension_id),
            name(extension_name),
            ExtensionVersion::new(version).unwrap(),
            true,
            Reference::new("public", false).unwrap(),
            Some("kept".into()),
        )
    }

    fn simple_partition(partition_id: &str, partition_name: &str, parent_qualified: &str) -> Table {
        Table::new(
            id(partition_id),
            name(partition_name),
            Some("kept".into()),
            false,
            vec![simple_column("col_id", "id")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            Some(PartitionMembership::new(
                Reference::new(parent_qualified, false).unwrap(),
                "FOR VALUES FROM (0) TO (100)",
                false,
            )),
        )
    }

    fn simple_policy(policy_id: &str, policy_name: &str) -> RlsPolicy {
        RlsPolicy::new(
            id(policy_id),
            name(policy_name),
            true,
            PolicyCommand::Select,
            Vec::new(),
            Some("true".into()),
            None,
            None,
        )
    }

    fn table_with_policies(
        table_id: &str,
        table_name: &str,
        columns: Vec<Column>,
        policies: Vec<RlsPolicy>,
        row_security: RowSecurity,
    ) -> Table {
        Table::new(
            id(table_id),
            name(table_name),
            Some("kept".into()),
            false,
            columns,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            row_security,
            policies,
            None,
            None,
        )
    }

    fn extension_create(extension: Extension) -> EditOperation {
        EditOperation::Create(EntityDraft::Extension(extension))
    }

    fn extension_update(target_name: &str, extension: Extension) -> EditOperation {
        EditOperation::Update {
            target: EntityRef::new(name("public"), name(target_name), EntityKind::Extension)
                .unwrap(),
            draft: EntityDraft::Extension(extension),
        }
    }

    fn partition_create(schema: &str, parent_table: &str, partition: Table) -> EditOperation {
        EditOperation::Create(EntityDraft::Partition {
            schema: name(schema),
            parent_table: name(parent_table),
            partition,
        })
    }

    fn partition_update(
        target_name: &str,
        schema: &str,
        parent_table: &str,
        partition: Table,
    ) -> EditOperation {
        EditOperation::Update {
            target: EntityRef::with_parent_table(
                name(schema),
                name(parent_table),
                name(target_name),
                EntityKind::Partition,
            )
            .unwrap(),
            draft: EntityDraft::Partition {
                schema: name(schema),
                parent_table: name(parent_table),
                partition,
            },
        }
    }

    fn rls_policy_create(schema: &str, table: &str, policy: RlsPolicy) -> EditOperation {
        EditOperation::Create(EntityDraft::RlsPolicy {
            schema: name(schema),
            table: name(table),
            policy,
        })
    }

    fn rls_policy_update(
        target_name: &str,
        schema: &str,
        table: &str,
        policy: RlsPolicy,
    ) -> EditOperation {
        EditOperation::Update {
            target: EntityRef::with_parent_table(
                name(schema),
                name(table),
                name(target_name),
                EntityKind::RlsPolicy,
            )
            .unwrap(),
            draft: EntityDraft::RlsPolicy {
                schema: name(schema),
                table: name(table),
                policy,
            },
        }
    }

    #[test]
    fn create_appends_an_extension_to_the_list() {
        let sibling = simple_extension("ext_citext", "citext", "1.6");
        let mut extensions = vec![sibling.clone()];
        let created = simple_extension("ext_pgcrypto", "pgcrypto", "1.3");
        apply_extension(&mut extensions, &extension_create(created.clone())).unwrap();

        assert_eq!(extensions, vec![sibling, created]);
    }

    #[test]
    fn create_first_extension_into_an_empty_list_is_valid() {
        let mut extensions = Vec::new();
        let created = simple_extension("ext_pgcrypto", "pgcrypto", "1.3");
        apply_extension(&mut extensions, &extension_create(created.clone())).unwrap();

        assert_eq!(extensions, std::slice::from_ref(&created));
    }

    #[test]
    fn update_replaces_the_extension_by_entity_id_and_preserves_siblings() {
        let citext = simple_extension("ext_citext", "citext", "1.6");
        let pgcrypto = simple_extension("ext_pgcrypto", "pgcrypto", "1.3");
        let mut extensions = vec![citext.clone(), pgcrypto];
        let renamed = simple_extension("ext_pgcrypto", "pgcrypto_renamed", "1.4");
        apply_extension(
            &mut extensions,
            &extension_update("pgcrypto", renamed.clone()),
        )
        .unwrap();

        assert_eq!(extensions, vec![citext, renamed]);
    }

    #[test]
    fn update_looks_up_the_extension_by_draft_entity_id_not_target_name() {
        let mut extensions = vec![
            simple_extension("ext_citext", "citext", "1.6"),
            simple_extension("ext_pgcrypto", "pgcrypto", "1.3"),
        ];
        apply_extension(
            &mut extensions,
            &extension_update(
                "citext",
                simple_extension("ext_pgcrypto", "pgcrypto_renamed", "1.4"),
            ),
        )
        .unwrap();

        assert_eq!(extensions[0].id().as_str(), "ext_citext");
        assert_eq!(extensions[0].name().as_str(), "citext");
        assert_eq!(extensions[1].id().as_str(), "ext_pgcrypto");
        assert_eq!(extensions[1].name().as_str(), "pgcrypto_renamed");
        assert_eq!(extensions[1].version().as_str(), "1.4");
    }

    #[test]
    fn update_of_an_unknown_extension_entity_id_returns_a_typed_error() {
        let original = vec![simple_extension("ext_citext", "citext", "1.6")];
        let mut extensions = original.clone();
        let err = apply_extension(
            &mut extensions,
            &extension_update("citext", simple_extension("ext_missing", "missing", "1.0")),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyExtensionError::ExtensionNotFound {
                id: "ext_missing".into(),
            }
        );
        assert_eq!(extensions, original);
    }

    #[test]
    fn extension_delete_is_not_applied() {
        let original = vec![simple_extension("ext_pgcrypto", "pgcrypto", "1.3")];
        let mut extensions = original.clone();
        let err = apply_extension(
            &mut extensions,
            &EditOperation::Delete(
                EntityRef::new(name("public"), name("pgcrypto"), EntityKind::Extension).unwrap(),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyExtensionError::ExtensionDeleteNotApplied {
                name: "pgcrypto".into(),
            }
        );
        assert_eq!(extensions, original);
    }

    #[test]
    fn partition_draft_is_rejected_by_apply_extension() {
        let mut extensions = Vec::new();
        let err = apply_extension(&mut extensions, &EditOperation::Create(partition_draft()))
            .unwrap_err();

        assert_eq!(
            err,
            ApplyExtensionError::NotExtension {
                kind: EntityKind::Partition,
            }
        );
        assert!(extensions.is_empty());
    }

    #[test]
    fn non_extension_operations_are_rejected_by_apply_extension() {
        let mut extensions = Vec::new();
        let table_err = apply_extension(
            &mut extensions,
            &table_create("sales", simple_table("tbl_orders", "orders", Vec::new())),
        )
        .unwrap_err();
        assert_eq!(
            table_err,
            ApplyExtensionError::NotExtension {
                kind: EntityKind::Table,
            }
        );
        assert!(extensions.is_empty());
    }

    #[test]
    fn create_appends_a_partition_to_the_owning_schema_tables() {
        let parent = simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]);
        let sibling = simple_table(
            "tbl_invoices",
            "invoices",
            vec![simple_column("col_id", "id")],
        );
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
            vec![parent.clone(), sibling.clone()],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        let created = simple_partition("tbl_orders_p0", "orders_p0", "sales.orders");
        apply_partition(
            &mut schemas,
            &partition_create("sales", "orders", created.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].tables(), &[parent, sibling, created]);
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
        assert_eq!(schemas[0].comment(), Some("stock"));
    }

    #[test]
    fn create_first_partition_alongside_the_parent_is_valid() {
        let parent = simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]);
        let mut schemas = vec![schema_with_table("sch_sales", "sales", parent.clone())];
        let created = simple_partition("tbl_orders_p0", "orders_p0", "sales.orders");
        apply_partition(
            &mut schemas,
            &partition_create("sales", "orders", created.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].tables(), &[parent, created]);
    }

    #[test]
    fn create_partition_with_an_absent_schema_is_an_error() {
        let original = vec![empty_schema_model("sch_hr", "hr", None)];
        let mut schemas = original.clone();
        let err = apply_partition(
            &mut schemas,
            &partition_create(
                "sales",
                "orders",
                simple_partition("tbl_orders_p0", "orders_p0", "sales.orders"),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyPartitionError::SchemaNotFound {
                name: "sales".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn create_partition_with_an_absent_parent_table_is_an_error() {
        let original = vec![empty_schema_model("sch_sales", "sales", None)];
        let mut schemas = original.clone();
        let err = apply_partition(
            &mut schemas,
            &partition_create(
                "sales",
                "orders",
                simple_partition("tbl_orders_p0", "orders_p0", "sales.orders"),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyPartitionError::ParentTableNotFound {
                schema: "sales".into(),
                name: "orders".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn update_replaces_the_partition_by_entity_id_and_preserves_siblings() {
        let parent = simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]);
        let p0 = simple_partition("tbl_orders_p0", "orders_p0", "sales.orders");
        let p1 = simple_partition("tbl_orders_p1", "orders_p1", "sales.orders");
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
            vec![parent.clone(), p0, p1.clone()],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        let renamed = simple_partition("tbl_orders_p0", "orders_part0", "sales.orders");
        apply_partition(
            &mut schemas,
            &partition_update("orders_p0", "sales", "orders", renamed.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].tables(), &[parent, renamed, p1]);
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
        assert_eq!(schemas[0].name().as_str(), "sales");
    }

    #[test]
    fn update_looks_up_the_partition_by_draft_entity_id_not_target_name() {
        let parent = simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]);
        let mut schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![
                parent,
                simple_partition("tbl_orders_p0", "orders_p0", "sales.orders"),
                simple_partition("tbl_orders_p1", "orders_p1", "sales.orders"),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        apply_partition(
            &mut schemas,
            &partition_update(
                "orders_p0",
                "sales",
                "orders",
                simple_partition("tbl_orders_p1", "orders_part1", "sales.orders"),
            ),
        )
        .unwrap();

        assert_eq!(schemas[0].tables()[1].id().as_str(), "tbl_orders_p0");
        assert_eq!(schemas[0].tables()[1].name().as_str(), "orders_p0");
        assert_eq!(schemas[0].tables()[2].id().as_str(), "tbl_orders_p1");
        assert_eq!(schemas[0].tables()[2].name().as_str(), "orders_part1");
    }

    #[test]
    fn update_of_an_unknown_partition_entity_id_returns_a_typed_error() {
        let original = vec![schema_with_table(
            "sch_sales",
            "sales",
            simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]),
        )];
        let mut schemas = original.clone();
        let err = apply_partition(
            &mut schemas,
            &partition_update(
                "orders_p0",
                "sales",
                "orders",
                simple_partition("tbl_missing", "orders_missing", "sales.orders"),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyPartitionError::PartitionNotFound {
                id: "tbl_missing".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn update_partition_with_an_absent_parent_table_is_an_error() {
        let original = vec![schema_with_table(
            "sch_sales",
            "sales",
            simple_partition("tbl_orders_p0", "orders_p0", "sales.orders"),
        )];
        let mut schemas = original.clone();
        let err = apply_partition(
            &mut schemas,
            &partition_update(
                "orders_p0",
                "sales",
                "orders",
                simple_partition("tbl_orders_p0", "orders_part0", "sales.orders"),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyPartitionError::ParentTableNotFound {
                schema: "sales".into(),
                name: "orders".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn partition_delete_is_not_applied() {
        let original = vec![schema_with_table(
            "sch_sales",
            "sales",
            simple_partition("tbl_orders_p0", "orders_p0", "sales.orders"),
        )];
        let mut schemas = original.clone();
        let err = apply_partition(
            &mut schemas,
            &EditOperation::Delete(
                EntityRef::with_parent_table(
                    name("sales"),
                    name("orders"),
                    name("orders_p0"),
                    EntityKind::Partition,
                )
                .unwrap(),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyPartitionError::PartitionDeleteNotApplied {
                name: "orders_p0".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn table_draft_is_rejected_by_apply_partition() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let err = apply_partition(
            &mut schemas,
            &table_create("sales", simple_table("tbl_orders", "orders", Vec::new())),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyPartitionError::NotPartition {
                kind: EntityKind::Table,
            }
        );
        assert!(schemas[0].tables().is_empty());
    }

    #[test]
    fn non_partition_operations_are_rejected_by_apply_partition() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let extension_err = apply_partition(
            &mut schemas,
            &extension_create(simple_extension("ext_pgcrypto", "pgcrypto", "1.3")),
        )
        .unwrap_err();
        assert_eq!(
            extension_err,
            ApplyPartitionError::NotPartition {
                kind: EntityKind::Extension,
            }
        );
        assert!(schemas[0].tables().is_empty());
    }

    #[test]
    fn create_appends_an_rls_policy_to_the_parent_table() {
        let existing = simple_policy("pol_orders_select", "orders_select");
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_policies(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![existing.clone()],
                RowSecurity::new(false, false),
            ),
        )];
        let added = simple_policy("pol_orders_admin", "orders_admin");
        apply_rls_policy(
            &mut schemas,
            &rls_policy_create("sales", "orders", added.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].tables()[0].rls_policies(), &[existing, added]);
        assert_eq!(schemas[0].tables()[0].columns()[0].name().as_str(), "id");
        assert_eq!(schemas[0].tables()[0].comment(), Some("kept"));
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
    }

    #[test]
    fn create_first_rls_policy_on_an_existing_table_is_valid() {
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]),
        )];
        let created = simple_policy("pol_orders_select", "orders_select");
        apply_rls_policy(
            &mut schemas,
            &rls_policy_create("sales", "orders", created.clone()),
        )
        .unwrap();

        assert_eq!(
            schemas[0].tables()[0].rls_policies(),
            std::slice::from_ref(&created)
        );
    }

    #[test]
    fn create_rls_policy_with_an_absent_schema_is_an_error() {
        let original = vec![empty_schema_model("sch_hr", "hr", None)];
        let mut schemas = original.clone();
        let err = apply_rls_policy(
            &mut schemas,
            &rls_policy_create(
                "sales",
                "orders",
                simple_policy("pol_orders_select", "orders_select"),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyRlsPolicyError::SchemaNotFound {
                name: "sales".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn create_rls_policy_with_an_absent_parent_table_is_an_error() {
        let original = vec![empty_schema_model("sch_sales", "sales", None)];
        let mut schemas = original.clone();
        let err = apply_rls_policy(
            &mut schemas,
            &rls_policy_create(
                "sales",
                "orders",
                simple_policy("pol_orders_select", "orders_select"),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyRlsPolicyError::ParentTableNotFound {
                schema: "sales".into(),
                name: "orders".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn update_replaces_the_rls_policy_by_entity_id_and_preserves_siblings() {
        let select = simple_policy("pol_orders_select", "orders_select");
        let admin = simple_policy("pol_orders_admin", "orders_admin");
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_policies(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![select.clone(), admin],
                RowSecurity::new(false, false),
            ),
        )];
        let renamed = simple_policy("pol_orders_admin", "orders_admins");
        apply_rls_policy(
            &mut schemas,
            &rls_policy_update("orders_admin", "sales", "orders", renamed.clone()),
        )
        .unwrap();

        assert_eq!(schemas[0].tables()[0].rls_policies(), &[select, renamed]);
        assert_eq!(schemas[0].tables()[0].columns()[0].name().as_str(), "id");
        assert_eq!(schemas[0].tables()[0].comment(), Some("kept"));
        assert_eq!(schemas[0].enum_types()[0].name().as_str(), "status");
    }

    #[test]
    fn update_looks_up_the_rls_policy_by_draft_entity_id_not_target_name() {
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_policies(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![
                    simple_policy("pol_orders_select", "orders_select"),
                    simple_policy("pol_orders_admin", "orders_admin"),
                ],
                RowSecurity::new(false, false),
            ),
        )];
        apply_rls_policy(
            &mut schemas,
            &rls_policy_update(
                "orders_select",
                "sales",
                "orders",
                simple_policy("pol_orders_admin", "orders_admins"),
            ),
        )
        .unwrap();

        assert_eq!(
            schemas[0].tables()[0].rls_policies()[0].id().as_str(),
            "pol_orders_select"
        );
        assert_eq!(
            schemas[0].tables()[0].rls_policies()[0].name().as_str(),
            "orders_select"
        );
        assert_eq!(
            schemas[0].tables()[0].rls_policies()[1].id().as_str(),
            "pol_orders_admin"
        );
        assert_eq!(
            schemas[0].tables()[0].rls_policies()[1].name().as_str(),
            "orders_admins"
        );
    }

    #[test]
    fn update_of_an_unknown_rls_policy_entity_id_returns_a_typed_error() {
        let original = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_policies(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![simple_policy("pol_orders_select", "orders_select")],
                RowSecurity::new(false, false),
            ),
        )];
        let mut schemas = original.clone();
        let err = apply_rls_policy(
            &mut schemas,
            &rls_policy_update(
                "orders_select",
                "sales",
                "orders",
                simple_policy("pol_missing", "orders_missing"),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyRlsPolicyError::RlsPolicyNotFound {
                id: "pol_missing".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn rls_policy_apply_does_not_change_row_security_flags() {
        let mut schemas = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_policies(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                Vec::new(),
                RowSecurity::new(true, true),
            ),
        )];
        apply_rls_policy(
            &mut schemas,
            &rls_policy_create(
                "sales",
                "orders",
                simple_policy("pol_orders_select", "orders_select"),
            ),
        )
        .unwrap();

        assert_eq!(
            schemas[0].tables()[0].row_security(),
            RowSecurity::new(true, true)
        );
    }

    #[test]
    fn rls_policy_delete_is_not_applied() {
        let original = vec![schema_with_table(
            "sch_sales",
            "sales",
            table_with_policies(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
                vec![simple_policy("pol_orders_select", "orders_select")],
                RowSecurity::new(false, false),
            ),
        )];
        let mut schemas = original.clone();
        let err = apply_rls_policy(
            &mut schemas,
            &EditOperation::Delete(
                EntityRef::with_parent_table(
                    name("sales"),
                    name("orders"),
                    name("orders_select"),
                    EntityKind::RlsPolicy,
                )
                .unwrap(),
            ),
        )
        .unwrap_err();

        assert_eq!(
            err,
            ApplyRlsPolicyError::RlsPolicyDeleteNotApplied {
                name: "orders_select".into(),
            }
        );
        assert_eq!(schemas, original);
    }

    #[test]
    fn partition_draft_is_rejected_by_apply_rls_policy() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let err =
            apply_rls_policy(&mut schemas, &EditOperation::Create(partition_draft())).unwrap_err();

        assert_eq!(
            err,
            ApplyRlsPolicyError::NotRlsPolicy {
                kind: EntityKind::Partition,
            }
        );
    }

    #[test]
    fn non_rls_policy_operations_are_rejected_by_apply_rls_policy() {
        let mut schemas = vec![empty_schema_model("sch_sales", "sales", None)];
        let table_err = apply_rls_policy(
            &mut schemas,
            &table_create("sales", simple_table("tbl_orders", "orders", Vec::new())),
        )
        .unwrap_err();
        assert_eq!(
            table_err,
            ApplyRlsPolicyError::NotRlsPolicy {
                kind: EntityKind::Table,
            }
        );
        assert!(schemas[0].tables().is_empty());
    }

    /// PostgreSQL 17's `pg_get_keywords()` as `word:catcode` pairs, dumped
    /// from a live server (`U` unreserved, `C` column name, `T` type or
    /// function name, `R` reserved).
    const PG17_KEYWORDS: &str = "abort:U absent:U absolute:U access:U action:U add:U admin:U after:U aggregate:U \
         all:R also:U alter:U always:U analyse:R analyze:R and:R any:R array:R as:R asc:R \
         asensitive:U assertion:U assignment:U asymmetric:R at:U atomic:U attach:U \
         attribute:U authorization:T backward:U before:U begin:U between:C bigint:C binary:T \
         bit:C boolean:C both:R breadth:U by:U cache:U call:U called:U cascade:U cascaded:U \
         case:R cast:R catalog:U chain:U char:C character:C characteristics:U check:R \
         checkpoint:U class:U close:U cluster:U coalesce:C collate:R collation:T column:R \
         columns:U comment:U comments:U commit:U committed:U compression:U concurrently:T \
         conditional:U configuration:U conflict:U connection:U constraint:R constraints:U \
         content:U continue:U conversion:U copy:U cost:U create:R cross:T csv:U cube:U \
         current:U current_catalog:R current_date:R current_role:R current_schema:T \
         current_time:R current_timestamp:R current_user:R cursor:U cycle:U data:U \
         database:U day:U deallocate:U dec:C decimal:C declare:U default:R defaults:U \
         deferrable:R deferred:U definer:U delete:U delimiter:U delimiters:U depends:U \
         depth:U desc:R detach:U dictionary:U disable:U discard:U distinct:R do:R document:U \
         domain:U double:U drop:U each:U else:R empty:U enable:U encoding:U encrypted:U \
         end:R enum:U error:U escape:U event:U except:R exclude:U excluding:U exclusive:U \
         execute:U exists:C explain:U expression:U extension:U external:U extract:C false:R \
         family:U fetch:R filter:U finalize:U first:U float:C following:U for:R force:U \
         foreign:R format:U forward:U freeze:T from:R full:T function:U functions:U \
         generated:U global:U grant:R granted:U greatest:C group:R grouping:C groups:U \
         handler:U having:R header:U hold:U hour:U identity:U if:U ilike:T immediate:U \
         immutable:U implicit:U import:U in:R include:U including:U increment:U indent:U \
         index:U indexes:U inherit:U inherits:U initially:R inline:U inner:T inout:C input:U \
         insensitive:U insert:U instead:U int:C integer:C intersect:R interval:C into:R \
         invoker:U is:T isnull:T isolation:U join:T json:C json_array:C json_arrayagg:C \
         json_exists:C json_object:C json_objectagg:C json_query:C json_scalar:C \
         json_serialize:C json_table:C json_value:C keep:U key:U keys:U label:U language:U \
         large:U last:U lateral:R leading:R leakproof:U least:C left:T level:U like:T \
         limit:R listen:U load:U local:U localtime:R localtimestamp:R location:U lock:U \
         locked:U logged:U mapping:U match:U matched:U materialized:U maxvalue:U merge:U \
         merge_action:C method:U minute:U minvalue:U mode:U month:U move:U name:U names:U \
         national:C natural:T nchar:C nested:U new:U next:U nfc:U nfd:U nfkc:U nfkd:U no:U \
         none:C normalize:C normalized:U not:R nothing:U notify:U notnull:T nowait:U null:R \
         nullif:C nulls:U numeric:C object:U of:U off:U offset:R oids:U old:U omit:U on:R \
         only:R operator:U option:U options:U or:R order:R ordinality:U others:U out:C \
         outer:T over:U overlaps:T overlay:C overriding:U owned:U owner:U parallel:U \
         parameter:U parser:U partial:U partition:U passing:U password:U path:U placing:R \
         plan:U plans:U policy:U position:C preceding:U precision:C prepare:U prepared:U \
         preserve:U primary:R prior:U privileges:U procedural:U procedure:U procedures:U \
         program:U publication:U quote:U quotes:U range:U read:U real:C reassign:U recheck:U \
         recursive:U ref:U references:R referencing:U refresh:U reindex:U relative:U \
         release:U rename:U repeatable:U replace:U replica:U reset:U restart:U restrict:U \
         return:U returning:R returns:U revoke:U right:T role:U rollback:U rollup:U \
         routine:U routines:U row:C rows:U rule:U savepoint:U scalar:U schema:U schemas:U \
         scroll:U search:U second:U security:U select:R sequence:U sequences:U \
         serializable:U server:U session:U session_user:R set:U setof:C sets:U share:U \
         show:U similar:T simple:U skip:U smallint:C snapshot:U some:R source:U sql:U \
         stable:U standalone:U start:U statement:U statistics:U stdin:U stdout:U storage:U \
         stored:U strict:U string:U strip:U subscription:U substring:C support:U symmetric:R \
         sysid:U system:U system_user:R table:R tables:U tablesample:T tablespace:U target:U \
         temp:U template:U temporary:U text:U then:R ties:U time:C timestamp:C to:R \
         trailing:R transaction:U transform:U treat:C trigger:U trim:C true:R truncate:U \
         trusted:U type:U types:U uescape:U unbounded:U uncommitted:U unconditional:U \
         unencrypted:U union:R unique:R unknown:U unlisten:U unlogged:U until:U update:U \
         user:R using:R vacuum:U valid:U validate:U validator:U value:U values:C varchar:C \
         variadic:R varying:U verbose:T version:U view:U views:U volatile:U when:R where:R \
         whitespace:U window:R with:R within:U without:U work:U wrapper:U write:U xml:U \
         xmlattributes:C xmlconcat:C xmlelement:C xmlexists:C xmlforest:C xmlnamespaces:C \
         xmlparse:C xmlpi:C xmlroot:C xmlserialize:C xmltable:C year:U yes:U zone:U ";

    /// Whether PostgreSQL's `quote_identifier()` prints `candidate` bare,
    /// written from that function's rule and the keyword dump above rather
    /// than from the production predicate: a leading `a-z` or `_`, then only
    /// `a-z`, `0-9` and `_`, and not a keyword of any category but `U`.
    fn quote_ident_leaves_bare(candidate: &str) -> bool {
        let mut chars = candidate.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        let lexically_safe = (first.is_ascii_lowercase() || first == '_')
            && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        lexically_safe
            && !PG17_KEYWORDS.split_whitespace().any(|entry| {
                entry
                    .split_once(':')
                    .is_some_and(|(word, category)| word == candidate && category != "U")
            })
    }

    const PARTITION_KEY_COLUMNS: [&str; 3] = ["region", "created_on", "tenant"];

    fn partition_key_membership() -> PartitionMembership {
        PartitionMembership::new(
            Reference::new("sales.orders", false).unwrap(),
            "FOR VALUES FROM (0) TO (100)",
            false,
        )
    }

    /// A table with the columns `region`, `created_on`, `tenant` and `id`,
    /// partitioned by the first `key_len` of them. `renamed` gives the new
    /// name of one key column, by position.
    fn partition_keyed_table(
        table_id: &str,
        table_name: &str,
        key_len: usize,
        renamed: Option<(usize, &str)>,
        membership: Option<PartitionMembership>,
    ) -> Table {
        let mut columns: Vec<Column> = PARTITION_KEY_COLUMNS
            .iter()
            .enumerate()
            .map(|(position, original)| {
                let column_name = match renamed {
                    Some((renamed_position, new_name)) if renamed_position == position => new_name,
                    _ => original,
                };
                simple_column(&format!("{table_id}_col{position}"), column_name)
            })
            .collect();
        columns.push(simple_column(&format!("{table_id}_col_id"), "id"));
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
            Some(crate::model::Partitioning::new(
                crate::model::PartitionStrategy::Range,
                PARTITION_KEY_COLUMNS[..key_len]
                    .iter()
                    .map(|entry| (*entry).to_owned())
                    .collect(),
            )),
            membership,
        )
    }

    /// A partitioned parent, a sub-partitioned partition of it, and an
    /// unrelated table, all in schema `sales`.
    fn partition_key_world(key_len: usize) -> Vec<SchemaModel> {
        vec![with_tables(
            &empty_schema_model("sch_sales", "sales", None),
            vec![
                partition_keyed_table("tbl_orders", "orders", key_len, None, None),
                partition_keyed_table(
                    "tbl_orders_p",
                    "orders_p",
                    key_len,
                    None,
                    Some(partition_key_membership()),
                ),
                simple_table(
                    "tbl_invoices",
                    "invoices",
                    vec![simple_column("tbl_invoices_col_id", "id")],
                ),
            ],
        )]
    }

    #[derive(Clone, Copy, Debug)]
    enum PartitionKeyEntryPoint {
        Column,
        Table,
        Partition,
    }

    const PARTITION_KEY_ENTRY_POINTS: [PartitionKeyEntryPoint; 3] = [
        PartitionKeyEntryPoint::Column,
        PartitionKeyEntryPoint::Table,
        PartitionKeyEntryPoint::Partition,
    ];

    /// The operation renaming key column `position`, and the id of the
    /// entity that owns the partition key it names.
    fn partition_key_rename_operation(
        entry_point: PartitionKeyEntryPoint,
        key_len: usize,
        position: usize,
        new_name: &str,
    ) -> (EditOperation, &'static str) {
        let renamed = Some((position, new_name));
        match entry_point {
            PartitionKeyEntryPoint::Column => (
                column_update(
                    PARTITION_KEY_COLUMNS[position],
                    "sales",
                    "orders",
                    simple_column(&format!("tbl_orders_col{position}"), new_name),
                ),
                "tbl_orders",
            ),
            PartitionKeyEntryPoint::Table => (
                table_update(
                    "orders",
                    "sales",
                    partition_keyed_table("tbl_orders", "orders", key_len, renamed, None),
                ),
                "tbl_orders",
            ),
            PartitionKeyEntryPoint::Partition => (
                partition_update(
                    "orders_p",
                    "sales",
                    "orders",
                    partition_keyed_table(
                        "tbl_orders_p",
                        "orders_p",
                        key_len,
                        renamed,
                        Some(partition_key_membership()),
                    ),
                ),
                "tbl_orders_p",
            ),
        }
    }

    fn partition_key_of<'a>(schemas: &'a [SchemaModel], table_name: &str) -> &'a [String] {
        schemas[0]
            .tables()
            .iter()
            .find(|table| table.name().as_str() == table_name)
            .and_then(Table::partition_key)
            .unwrap()
    }

    fn rename_unrelated_invoices_table(service: &mut crate::editing::EditOperationService) {
        service
            .apply(&table_update(
                "invoices",
                "sales",
                simple_table(
                    "tbl_invoices",
                    "billing",
                    vec![simple_column("tbl_invoices_col_id", "id")],
                ),
            ))
            .expect("an unrelated table rename must commit");
    }

    /// Drive one rename of key column `position` and compare the editor's
    /// verdict with `bare`: a refusal is `UnsupportedRename` on that
    /// partition-key entry with nothing changed and no history entry; a
    /// commit rewrites exactly that entry, writes and loads, and undoes and
    /// redoes exactly. Either way an unrelated rename still commits after.
    fn drive_partition_key_rename(
        entry_point: PartitionKeyEntryPoint,
        key_len: usize,
        position: usize,
        new_name: &str,
        bare: bool,
    ) {
        let context =
            || format!("{entry_point:?} key_len={key_len} position={position} {new_name:?}");
        let original = partition_key_world(key_len);
        let mut service = crate::editing::EditOperationService::new(original.clone(), vec![]);
        let (operation, owner) =
            partition_key_rename_operation(entry_point, key_len, position, new_name);
        let result = service.apply(&operation);
        let owner_name = if owner == "tbl_orders" {
            "orders"
        } else {
            "orders_p"
        };
        if bare {
            result.unwrap_or_else(|error| panic!("{}: {error:?}", context()));
            let changed = service.schemas().to_vec();
            let mut expected: Vec<String> = PARTITION_KEY_COLUMNS[..key_len]
                .iter()
                .map(|entry| (*entry).to_owned())
                .collect();
            expected[position] = new_name.to_owned();
            assert_eq!(
                partition_key_of(&changed, owner_name),
                expected,
                "{}",
                context()
            );
            if let Err(error) = write_then_load(&changed) {
                panic!("{}: {error}", context());
            }
            assert!(service.undo(), "{}", context());
            assert_eq!(service.schemas(), original, "{}", context());
            assert!(service.redo(), "{}", context());
            assert_eq!(service.schemas(), changed, "{}", context());
        } else {
            let Err(crate::editing::CommitError::Invalid(report)) = result else {
                panic!("{}: expected a refusal, got {result:?}", context());
            };
            assert_eq!(
                report.diagnostics()[0].kind(),
                &crate::editing::DiagnosticKind::UnsupportedRename {
                    entity: owner.into(),
                    field: format!("partitionKey[{position}]"),
                },
                "{}",
                context()
            );
            assert_eq!(service.schemas(), original, "{}", context());
            assert!(!service.can_undo(), "{}", context());
        }
        rename_unrelated_invoices_table(&mut service);
    }

    /// The `(key length, renamed position)` layouts: sole, first, middle and
    /// last entry of keys of one to three columns.
    const PARTITION_KEY_LAYOUTS: [(usize, usize); 6] =
        [(1, 0), (2, 0), (2, 1), (3, 0), (3, 1), (3, 2)];

    fn drive_partition_key_names(names: &[String]) -> usize {
        let mut cases = 0;
        for new_name in names {
            let bare = quote_ident_leaves_bare(new_name);
            for entry_point in PARTITION_KEY_ENTRY_POINTS {
                for (key_len, position) in PARTITION_KEY_LAYOUTS {
                    drive_partition_key_rename(entry_point, key_len, position, new_name, bare);
                    cases += 1;
                }
            }
        }
        cases
    }

    #[test]
    fn rename_partition_key_column_refuses_a_new_name_that_would_need_quoting() {
        let names: Vec<String> = [
            "CreatedOn",
            "with space",
            "select",
            "between",
            "a.b",
            "--dash",
            "semi;colon",
            "quo\"te",
            "abc$def",
            "ünï",
            "x), (SELECT 1",
        ]
        .map(str::to_owned)
        .to_vec();
        for name in &names {
            assert!(!quote_ident_leaves_bare(name), "{name}");
        }
        assert_eq!(drive_partition_key_names(&names), names.len() * 18);
    }

    #[test]
    fn refused_partition_key_rename_leaves_unrelated_renames_possible() {
        let original = partition_key_world(2);
        let mut service = crate::editing::EditOperationService::new(original.clone(), vec![]);
        let (operation, _) =
            partition_key_rename_operation(PartitionKeyEntryPoint::Column, 2, 1, "quo\"te");
        assert!(
            matches!(
                service.apply(&operation),
                Err(crate::editing::CommitError::Invalid(_))
            ),
            "the quoting rename must be refused"
        );
        assert_eq!(service.schemas(), original);
        service
            .apply(&column_update(
                "id",
                "sales",
                "orders",
                simple_column("tbl_orders_col_id", "pk"),
            ))
            .expect("an unrelated column rename on the same table must commit");
        rename_unrelated_invoices_table(&mut service);
        assert_eq!(
            partition_key_of(service.schemas(), "orders"),
            ["region", "created_on"]
        );
        write_then_load(service.schemas()).unwrap();
    }

    #[test]
    fn rename_partition_key_column_to_a_bare_name_rewrites_the_entry() {
        for entry_point in PARTITION_KEY_ENTRY_POINTS {
            drive_partition_key_rename(entry_point, 2, 1, "occurred_on", true);
        }
    }

    /// Every keyword PostgreSQL 17 reports, each with a trailing underscore,
    /// the named quoting examples, and seeded generated names over
    /// `a-z A-Z 0-9 _ $ space " ' . ; - / * ( )` and ß İ Ω ǅ 漢, one to 63
    /// bytes, half of them shaped like bare identifiers.
    fn partition_key_name_corpus() -> Vec<String> {
        struct SplitMix(u64);
        impl SplitMix {
            fn below(&mut self, bound: usize) -> usize {
                self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
                let mut z = self.0;
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                usize::try_from(z ^ (z >> 31)).unwrap() % bound
            }
        }
        let full: Vec<char> = ('a'..='z')
            .chain('A'..='Z')
            .chain('0'..='9')
            .chain("_$ \"'.;-/*()ßİΩǅ漢".chars())
            .collect();
        let bare_first: Vec<char> = ('a'..='z').chain(['_']).collect();
        let bare_rest: Vec<char> = ('a'..='z').chain('0'..='9').chain(['_']).collect();
        let mut names = std::collections::BTreeSet::new();
        for entry in PG17_KEYWORDS.split_whitespace() {
            let word = entry.split_once(':').unwrap().0;
            names.insert(word.to_owned());
            names.insert(format!("{word}_"));
        }
        let mut random = SplitMix(0x5EED_0010);
        for index in 0..600 {
            let target_bytes = 1 + random.below(if index % 5 == 0 { 63 } else { 16 });
            let mut generated = String::new();
            while generated.len() < target_bytes {
                let pool = if index % 2 == 0 {
                    if generated.is_empty() {
                        &bare_first
                    } else {
                        &bare_rest
                    }
                } else {
                    &full
                };
                let next = pool[random.below(pool.len())];
                if generated.len() + next.len_utf8() > 63 {
                    break;
                }
                generated.push(next);
            }
            names.insert(generated);
        }
        names
            .into_iter()
            .filter(|candidate| {
                !candidate.trim().is_empty()
                    && !PARTITION_KEY_COLUMNS.contains(&candidate.as_str())
                    && candidate != "id"
            })
            .collect()
    }

    #[test]
    fn partition_key_rename_verdict_matches_quote_ident_over_the_driven_range() {
        let names = partition_key_name_corpus();
        let accepted = names.iter().filter(|n| quote_ident_leaves_bare(n)).count();
        assert!(
            accepted > 1000 && names.len() - accepted > 400,
            "{accepted} of {}",
            names.len()
        );
        let cases = drive_partition_key_names(&names);
        assert!(cases >= 12_000, "{cases} cases");
    }

    // ----- A schema rename detects every reference the renamed schema qualifies -----

    /// The 29 new schema names the driven matrices rotate through: bare,
    /// uppercase, spaced, keyword, quote-bearing and multibyte spellings.
    fn schema_rename_new_names() -> Vec<String> {
        let mut names: Vec<String> = [
            "renamed",
            "Upper",
            "with space",
            "quo\"te",
            "select",
            "between",
            "user",
            "über",
            "日本語",
            "a.b",
            "1abc",
            "x$y",
            "pg_thing",
            " padded ",
            "UPPER lower",
            "_",
            "tab\tname",
            "new\nline",
            "it's",
            "back\\slash",
            "semi;colon",
            "--dash",
            "/*c*/",
            "\"",
            "\"\"",
            "true",
            "null",
            "%",
        ]
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
        names.push("n".repeat(63));
        names
    }

    /// Where a SQL text sits in schema `app`: one world per site, with every
    /// other field benign.
    #[derive(Clone, Copy, Debug)]
    enum SqlSite {
        ViewDefinition,
        MatviewDefinition,
        MatviewIndexPredicate,
        MatviewIndexExpression,
        ColumnDefault,
        ColumnGenerated,
        CheckExpression,
        ExclusionPredicate,
        ExclusionElementExpression,
        IndexPredicate,
        IndexExpression,
        TriggerWhen,
        PolicyUsing,
        PolicyWithCheck,
        PartitionKey,
        DomainDefault,
        DomainCheck,
        FunctionArgumentDefault,
        FunctionBody,
        ProcedureArgumentDefault,
        ProcedureBody,
    }

    const SQL_SITES: [SqlSite; 21] = [
        SqlSite::ViewDefinition,
        SqlSite::MatviewDefinition,
        SqlSite::MatviewIndexPredicate,
        SqlSite::MatviewIndexExpression,
        SqlSite::ColumnDefault,
        SqlSite::ColumnGenerated,
        SqlSite::CheckExpression,
        SqlSite::ExclusionPredicate,
        SqlSite::ExclusionElementExpression,
        SqlSite::IndexPredicate,
        SqlSite::IndexExpression,
        SqlSite::TriggerWhen,
        SqlSite::PolicyUsing,
        SqlSite::PolicyWithCheck,
        SqlSite::PartitionKey,
        SqlSite::DomainDefault,
        SqlSite::DomainCheck,
        SqlSite::FunctionArgumentDefault,
        SqlSite::FunctionBody,
        SqlSite::ProcedureArgumentDefault,
        SqlSite::ProcedureBody,
    ];

    /// The entity id and field `Rename::unsupported` names for `site`.
    fn sql_site_field(site: SqlSite) -> (&'static str, &'static str) {
        match site {
            SqlSite::ViewDefinition => ("vw", "definition"),
            SqlSite::MatviewDefinition => ("mv", "definition"),
            SqlSite::MatviewIndexPredicate => ("mv_idx", "predicate"),
            SqlSite::MatviewIndexExpression => ("mv_idx", "columns[0].expression"),
            SqlSite::ColumnDefault => ("col", "defaultExpression"),
            SqlSite::ColumnGenerated => ("col", "generatedExpression"),
            SqlSite::CheckExpression => ("con", "expression"),
            SqlSite::ExclusionPredicate => ("con", "predicate"),
            SqlSite::ExclusionElementExpression => ("con", "elements[0].expression"),
            SqlSite::IndexPredicate => ("idx", "predicate"),
            SqlSite::IndexExpression => ("idx", "columns[0].expression"),
            SqlSite::TriggerWhen => ("trg", "whenExpression"),
            SqlSite::PolicyUsing => ("pol", "usingExpression"),
            SqlSite::PolicyWithCheck => ("pol", "withCheckExpression"),
            SqlSite::PartitionKey => ("tbl", "partitionKey[0]"),
            SqlSite::DomainDefault => ("dom", "defaultExpression"),
            SqlSite::DomainCheck => ("dom", "checkConstraints[0].expression"),
            SqlSite::FunctionArgumentDefault => ("fn", "arguments[0].defaultExpression"),
            SqlSite::FunctionBody => ("fn", "sourceCode"),
            SqlSite::ProcedureArgumentDefault => ("proc", "arguments[0].defaultExpression"),
            SqlSite::ProcedureBody => ("proc", "sourceCode"),
        }
    }

    fn argument_with_default(default: Option<&str>) -> Argument {
        Argument::new(
            None,
            data_type("integer"),
            ArgumentMode::In,
            default.map(str::to_owned),
        )
    }

    /// Schema `app` with `text` at `site`.
    fn sql_site_world(site: SqlSite, text: &str) -> SchemaModel {
        let text = text.to_owned();
        let mut rule = ColumnGenerationRule::None;
        let mut constraints = Vec::new();
        let mut indexes = Vec::new();
        let mut triggers = Vec::new();
        let mut policies = Vec::new();
        let mut partitioning = None;
        let mut domains = Vec::new();
        let mut views = Vec::new();
        let mut matviews = Vec::new();
        let mut functions = Vec::new();
        let mut procedures = Vec::new();
        let matview = |definition: &str, indexes: Vec<Index>| {
            MaterializedView::new(
                id("mv"),
                name("mv"),
                vec![],
                Definition::new(definition).unwrap(),
                vec![],
                true,
                indexes,
                None,
            )
        };
        let index = |index_id: &str, target: ColumnOrExpression, predicate: Option<String>| {
            Index::new(
                id(index_id),
                name(index_id),
                false,
                btree(),
                vec![IndexColumn::new(target, None, None, None, None)],
                vec![],
                false,
                predicate,
            )
        };
        let column_target = || ColumnOrExpression::Column("c".into());
        let exclusion = |predicate: Option<String>, target: ColumnOrExpression| {
            Constraint::new(
                id("con"),
                name("con"),
                ConstraintKind::Exclusion {
                    using: AccessMethod::new("gist").unwrap(),
                    elements: vec![ExclusionElement::new(target, None, None, None, None, "=")],
                    predicate,
                    include: vec![],
                    deferrability: Deferrability::NotDeferrable,
                },
            )
        };
        let trigger = |when: Option<String>| {
            Trigger::new(
                id("trg"),
                name("trg"),
                TriggerTiming::After,
                vec![TriggerEvent::Insert],
                TriggerLevel::Row,
                Reference::new("app.audit", false).unwrap(),
                Vec::new(),
                None,
                when,
                None,
                None,
                true,
                None,
                None,
            )
        };
        let policy = |using: Option<String>, with_check: Option<String>| {
            RlsPolicy::new(
                id("pol"),
                name("pol"),
                true,
                PolicyCommand::Select,
                Vec::new(),
                using,
                with_check,
                None,
            )
        };
        match site {
            SqlSite::ViewDefinition => views.push(View::new(
                id("vw"),
                name("vw"),
                vec![],
                Definition::new(text).unwrap(),
                vec![],
                None,
                false,
                false,
                None,
            )),
            SqlSite::MatviewDefinition => matviews.push(matview(&text, vec![])),
            SqlSite::MatviewIndexPredicate => {
                matviews.push(matview(
                    "1",
                    vec![index("mv_idx", column_target(), Some(text))],
                ));
            }
            SqlSite::MatviewIndexExpression => matviews.push(matview(
                "1",
                vec![index("mv_idx", ColumnOrExpression::Expression(text), None)],
            )),
            SqlSite::ColumnDefault => rule = ColumnGenerationRule::DefaultExpression(text),
            SqlSite::ColumnGenerated => rule = ColumnGenerationRule::GeneratedExpression(text),
            SqlSite::CheckExpression => constraints.push(check_constraint("con", "con", &text)),
            SqlSite::ExclusionPredicate => constraints.push(exclusion(Some(text), column_target())),
            SqlSite::ExclusionElementExpression => {
                constraints.push(exclusion(None, ColumnOrExpression::Expression(text)));
            }
            SqlSite::IndexPredicate => indexes.push(index("idx", column_target(), Some(text))),
            SqlSite::IndexExpression => {
                indexes.push(index("idx", ColumnOrExpression::Expression(text), None));
            }
            SqlSite::TriggerWhen => triggers.push(trigger(Some(text))),
            SqlSite::PolicyUsing => policies.push(policy(Some(text), None)),
            SqlSite::PolicyWithCheck => policies.push(policy(None, Some(text))),
            SqlSite::PartitionKey => {
                partitioning = Some(crate::model::Partitioning::new(
                    crate::model::PartitionStrategy::Range,
                    vec![text],
                ));
            }
            SqlSite::DomainDefault => domains.push(DomainType::new(
                id("dom"),
                name("dom"),
                data_type("text"),
                None,
                false,
                Some(text),
                vec![],
                None,
            )),
            SqlSite::DomainCheck => domains.push(DomainType::new(
                id("dom"),
                name("dom"),
                data_type("text"),
                None,
                false,
                None,
                vec![DomainCheckConstraint::new(None, text, false)],
                None,
            )),
            SqlSite::FunctionArgumentDefault => functions.push(function_with_arguments(
                "fn",
                "fn",
                vec![argument_with_default(Some(&text))],
                "SELECT 1",
            )),
            SqlSite::FunctionBody => functions.push(simple_function("fn", "fn", &[], &text)),
            SqlSite::ProcedureArgumentDefault => procedures.push(Procedure::new(
                id("proc"),
                name("proc"),
                vec![argument_with_default(Some(&text))],
                Language::new("sql").unwrap(),
                RoutineSecurity::Invoker,
                Vec::new(),
                SourceCode::new("SELECT 1").unwrap(),
                None,
            )),
            SqlSite::ProcedureBody => procedures.push(simple_procedure("proc", "proc", &[], &text)),
        }
        let table = Table::new(
            id("tbl"),
            name("tbl"),
            None,
            false,
            vec![Column::new(
                id("col"),
                name("c"),
                data_type("integer"),
                None,
                false,
                rule,
                None,
            )],
            constraints,
            indexes,
            triggers,
            RowSecurity::new(false, false),
            policies,
            partitioning,
            None,
        );
        SchemaModel::new(
            id("sch_app"),
            name("app"),
            None,
            Vec::new(),
            Vec::new(),
            domains,
            Vec::new(),
            vec![table],
            views,
            matviews,
            functions,
            procedures,
        )
    }

    /// Where a `dataType` sits in schema `app`.
    #[derive(Clone, Copy, Debug)]
    enum TypeSite {
        TableColumn,
        ViewColumn,
        MatviewColumn,
        DomainBase,
        CompositeAttribute,
        FunctionArgument,
        FunctionReturn,
        ProcedureArgument,
    }

    const TYPE_SITES: [TypeSite; 8] = [
        TypeSite::TableColumn,
        TypeSite::ViewColumn,
        TypeSite::MatviewColumn,
        TypeSite::DomainBase,
        TypeSite::CompositeAttribute,
        TypeSite::FunctionArgument,
        TypeSite::FunctionReturn,
        TypeSite::ProcedureArgument,
    ];

    impl TypeSite {
        /// A table, view or materialized-view output column is retargeted
        /// when the new name is bare; every other site is refused.
        fn retargets(self) -> bool {
            matches!(
                self,
                TypeSite::TableColumn | TypeSite::ViewColumn | TypeSite::MatviewColumn
            )
        }

        fn field(self) -> (&'static str, &'static str) {
            match self {
                TypeSite::TableColumn => ("col", "dataType"),
                TypeSite::ViewColumn => ("vw", "columns[0].dataType"),
                TypeSite::MatviewColumn => ("mv", "columns[0].dataType"),
                TypeSite::DomainBase => ("dom", "baseType"),
                TypeSite::CompositeAttribute => ("comp", "attributes[0].dataType"),
                TypeSite::FunctionArgument => ("fn", "arguments[0].dataType"),
                TypeSite::FunctionReturn => ("fn", "returnType"),
                TypeSite::ProcedureArgument => ("proc", "arguments[0].dataType"),
            }
        }
    }

    /// Schema `app` with `type_text` as the `dataType` at `site`.
    fn type_site_world(site: TypeSite, type_text: &str) -> SchemaModel {
        let ty = data_type(type_text);
        let mut column_type = data_type("integer");
        let mut views = Vec::new();
        let mut matviews = Vec::new();
        let mut domains = Vec::new();
        let mut composites = Vec::new();
        let mut functions = Vec::new();
        let mut procedures = Vec::new();
        let view_column = |ty: DataType| vec![ViewColumn::new(name("v"), ty, None)];
        match site {
            TypeSite::TableColumn => column_type = ty,
            TypeSite::ViewColumn => views.push(View::new(
                id("vw"),
                name("vw"),
                view_column(ty),
                Definition::new("SELECT 1").unwrap(),
                vec![],
                None,
                false,
                false,
                None,
            )),
            TypeSite::MatviewColumn => matviews.push(MaterializedView::new(
                id("mv"),
                name("mv"),
                view_column(ty),
                Definition::new("SELECT 1").unwrap(),
                vec![],
                true,
                vec![],
                None,
            )),
            TypeSite::DomainBase => domains.push(DomainType::new(
                id("dom"),
                name("dom"),
                ty,
                None,
                false,
                None,
                vec![],
                None,
            )),
            TypeSite::CompositeAttribute => composites.push(CompositeType::new(
                id("comp"),
                name("comp"),
                vec![CompositeAttribute::new(name("a"), ty, None, None)],
                None,
            )),
            TypeSite::FunctionArgument => functions.push(Function::new(
                id("fn"),
                name("fn"),
                vec![Argument::new(None, ty, ArgumentMode::In, None)],
                data_type("integer"),
                false,
                Language::new("sql").unwrap(),
                Volatility::Immutable,
                RoutineSecurity::Invoker,
                vec![],
                true,
                ParallelSafety::Safe,
                false,
                100.0,
                0.0,
                SourceCode::new("SELECT 1").unwrap(),
                None,
            )),
            TypeSite::FunctionReturn => functions.push(Function::new(
                id("fn"),
                name("fn"),
                vec![],
                ty,
                false,
                Language::new("sql").unwrap(),
                Volatility::Immutable,
                RoutineSecurity::Invoker,
                vec![],
                true,
                ParallelSafety::Safe,
                false,
                100.0,
                0.0,
                SourceCode::new("SELECT 1").unwrap(),
                None,
            )),
            TypeSite::ProcedureArgument => procedures.push(Procedure::new(
                id("proc"),
                name("proc"),
                vec![Argument::new(None, ty, ArgumentMode::In, None)],
                Language::new("sql").unwrap(),
                RoutineSecurity::Invoker,
                Vec::new(),
                SourceCode::new("SELECT 1").unwrap(),
                None,
            )),
        }
        let table = simple_table(
            "tbl",
            "tbl",
            vec![Column::new(
                id("col"),
                name("c"),
                column_type,
                None,
                false,
                ColumnGenerationRule::None,
                None,
            )],
        );
        SchemaModel::new(
            id("sch_app"),
            name("app"),
            None,
            Vec::new(),
            Vec::new(),
            domains,
            composites,
            vec![table],
            views,
            matviews,
            functions,
            procedures,
        )
    }

    /// The schema being renamed (id `sch_old`): empty, or holding a table
    /// `t`, a function `f`, a sequence `s` and an enum `e`.
    fn old_schema_world(old: &str, populated: bool) -> SchemaModel {
        if !populated {
            return empty_schema_model("sch_old", old, None);
        }
        SchemaModel::new(
            id("sch_old"),
            name(old),
            None,
            vec![simple_sequence("old_seq", "s", None)],
            vec![simple_enum_type("old_enum", "e", &["a"])],
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "old_tbl",
                "t",
                vec![simple_column("old_col", "c")],
            )],
            Vec::new(),
            Vec::new(),
            vec![simple_function("old_fn", "f", &[], "SELECT 1")],
            Vec::new(),
        )
    }

    fn schema_rename_operation(old: &str, new: &str) -> EditOperation {
        EditOperation::Update {
            target: EntityRef::for_schema(name(old)),
            draft: EntityDraft::Schema(SchemaDraft::new(id("sch_old"), name(new), None)),
        }
    }

    fn quoted_identifier(raw: &str) -> String {
        format!("\"{}\"", raw.replace('"', "\"\""))
    }

    /// Every old schema name of the driven range with each way a SQL text
    /// can spell it, and whether PostgreSQL (or, for the Unicode uppercase
    /// spellings, the tokenizer's lowercasing) reads that spelling as the
    /// old name. A spelling written by hand from the identifier rules,
    /// never derived from the production tokenizer.
    fn schema_rename_old_names() -> Vec<(String, Vec<(String, bool)>)> {
        let long = "n".repeat(63);
        let spelled = |entries: &[(&str, bool)]| -> Vec<(String, bool)> {
            entries
                .iter()
                .map(|(spelling, names_old)| ((*spelling).to_owned(), *names_old))
                .collect()
        };
        vec![
            (
                "public".into(),
                spelled(&[
                    ("public", true),
                    ("\"public\"", true),
                    ("PUBLIC", true),
                    ("Public", true),
                    ("\"PUBLIC\"", false),
                ]),
            ),
            (
                "util".into(),
                spelled(&[
                    ("util", true),
                    ("\"util\"", true),
                    ("UTIL", true),
                    ("Util", true),
                    ("\"Util\"", false),
                ]),
            ),
            (
                "Util".into(),
                spelled(&[("\"Util\"", true), ("Util", false), ("UTIL", false)]),
            ),
            ("my util".into(), spelled(&[("\"my util\"", true)])),
            ("select".into(), spelled(&[("\"select\"", true)])),
            ("a.b".into(), spelled(&[("\"a.b\"", true)])),
            (
                "ünï".into(),
                spelled(&[("ünï", true), ("\"ünï\"", true), ("ÜNÏ", true)]),
            ),
            ("a\"b".into(), spelled(&[("\"a\"\"b\"", true)])),
            ("a'b".into(), spelled(&[("\"a'b\"", true)])),
            (
                "σς".into(),
                spelled(&[("\"σς\"", true), ("σς", true), ("ΣΣ", true), ("σσ", false)]),
            ),
            (
                long.clone(),
                vec![
                    (long.clone(), true),
                    (quoted_identifier(&long), true),
                    (long.to_uppercase(), true),
                ],
            ),
        ]
    }

    /// `spelled` with `suffix` added to its name, still one identifier.
    fn with_name_suffix(spelled: &str, suffix: &str) -> String {
        match spelled.strip_suffix('"') {
            Some(inner) => format!("{inner}{suffix}\""),
            None => format!("{spelled}{suffix}"),
        }
    }

    fn with_name_prefix(spelled: &str, prefix: &str) -> String {
        match spelled.strip_prefix('"') {
            Some(inner) => format!("\"{prefix}{inner}"),
            None => format!("{prefix}{spelled}"),
        }
    }

    /// SQL texts that qualify an object of the schema `spelled` names, in
    /// every shape the qualifier can take. Each is a mention by
    /// construction.
    fn sql_mention_texts(spelled: &str) -> Vec<String> {
        let literal = spelled.replace('\'', "''");
        vec![
            format!("{spelled}.m(1) > 0"),
            format!("code OPERATOR({spelled}.~) 'x'::text"),
            format!("(code)::{spelled}.t IS NOT NULL"),
            format!("(code)::{spelled}.t[] IS NOT NULL"),
            format!("code::{spelled}.t"),
            format!("nextval('{literal}.seq'::regclass)"),
            format!("nextval('{literal}.seq')"),
            format!("nextval(CAST('{literal}.seq' AS regclass))"),
            format!("'{literal}.seq'::pg_catalog.regclass"),
            format!("to_regclass('{literal}.t')"),
            format!("(SELECT 1 FROM {spelled}.t)"),
            format!("1 /* a */ + {spelled} /* b */ . m()"),
            format!("{spelled}\n.m()"),
        ]
    }

    /// SQL texts that contain the spelled schema name without qualifying
    /// anything of it: a string literal, comments, a dollar quote, a quoted
    /// dotted identifier, a bare use of the name, an alias qualifier and
    /// schemas that share its prefix or suffix.
    fn sql_non_mention_texts(spelled: &str, old: &str) -> Vec<String> {
        let literal = spelled.replace('\'', "''");
        vec![
            format!("code = '{literal}.m()'"),
            format!("CAST('{literal}.seq' AS text)"),
            format!("nextval('{literal}')"),
            format!("'{literal}'::regclass"),
            format!("1 -- {spelled}.m"),
            format!("1 /* {spelled}.m() */"),
            format!("$$ {spelled}.m() $$"),
            format!("{} + 1", quoted_identifier(&format!("{old}.m"))),
            format!("{spelled} + 1"),
            format!("t.{spelled} > 0"),
            format!("{}.m()", with_name_suffix(spelled, "x")),
            format!("{}.m()", with_name_prefix(spelled, "x_")),
        ]
    }

    /// Malformed texts that contain a mention of the schema.
    fn sql_malformed_mention_texts(spelled: &str, old: &str) -> Vec<String> {
        let literal = spelled.replace('\'', "''");
        vec![
            format!("/* {spelled}.m()"),
            format!("'{literal}.m"),
            format!("$$ {spelled}.m"),
            format!("\"{}.m", old.replace('"', "\"\"")),
        ]
    }

    /// Malformed texts naming nothing of any schema in the driven range.
    fn sql_malformed_unrelated_texts() -> Vec<String> {
        vec![
            "/* zzz".into(),
            "'zzz".into(),
            "$$ zzz".into(),
            "\"zzz".into(),
            "zzz /* zzz".into(),
        ]
    }

    /// `old` written with a backslash before its first letter that PostgreSQL
    /// reads as itself (not an escape letter), inside an `E''` literal.
    fn backslash_spelled(old: &str) -> Option<String> {
        if !old.chars().all(|c| c.is_ascii_lowercase()) {
            return None;
        }
        let position = old
            .char_indices()
            .skip(1)
            .find(|(_, c)| !"bfnrtuxv".contains(*c))?
            .0;
        Some(format!("{}\\{}", &old[..position], &old[position..]))
    }

    #[derive(Default)]
    struct SchemaRenameTally {
        mention_refused: usize,
        malformed_mention_refused: usize,
        malformed_populated_refused: usize,
        non_mention_committed: usize,
        malformed_unrelated_committed: usize,
        type_retargeted: usize,
        type_refused: usize,
        type_non_mention_committed: usize,
    }

    impl SchemaRenameTally {
        fn sql_cases(&self) -> usize {
            self.mention_refused
                + self.malformed_mention_refused
                + self.malformed_populated_refused
                + self.non_mention_committed
                + self.malformed_unrelated_committed
        }

        fn type_cases(&self) -> usize {
            self.type_retargeted + self.type_refused + self.type_non_mention_committed
        }
    }

    /// `world` renamed through `apply_schema`: a refusal names `(entity,
    /// field)` and leaves the model identical; a commit changes the old
    /// schema's name and nothing else.
    fn drive_schema_rename_sql(
        old: &str,
        populated: bool,
        site: SqlSite,
        text: &str,
        refused: bool,
        new_name: &str,
    ) {
        let context =
            || format!("old={old:?} populated={populated} {site:?} new={new_name:?} text={text:?}");
        let world = vec![old_schema_world(old, populated), sql_site_world(site, text)];
        let mut direct = world.clone();
        let result = apply_schema(&mut direct, &schema_rename_operation(old, new_name));
        if refused {
            let (entity, field) = sql_site_field(site);
            assert_eq!(
                result,
                Err(ApplySchemaError::UnsupportedRename {
                    entity: entity.into(),
                    field: field.into(),
                }),
                "{}",
                context()
            );
            assert_eq!(direct, world, "{}", context());
        } else {
            assert_eq!(result, Ok(()), "{}", context());
            let mut expected = world.clone();
            expected[0] = with_name_and_comment(&world[0], name(new_name), None);
            assert_eq!(direct, expected, "{}", context());
        }
    }

    /// One `dataType` case. `rest` is what follows the old qualifier when
    /// the text qualifies the old schema with no space before the rest,
    /// `Some(None)` when it qualifies it with a space the retarget refuses
    /// to carry, and `None` when it does not qualify it.
    fn drive_schema_rename_type(
        old: &str,
        populated: bool,
        site: TypeSite,
        text: &str,
        mention: Option<Option<&str>>,
        new_name: &str,
    ) -> bool {
        let context =
            || format!("old={old:?} populated={populated} {site:?} new={new_name:?} text={text:?}");
        let world = vec![
            old_schema_world(old, populated),
            type_site_world(site, text),
        ];
        let mut direct = world.clone();
        let result = apply_schema(&mut direct, &schema_rename_operation(old, new_name));
        let retarget_to = match mention {
            Some(Some(rest)) if site.retargets() && quote_ident_leaves_bare(new_name) => {
                Some(format!("{new_name}.{rest}"))
            }
            _ => None,
        };
        let mut expected = world.clone();
        expected[0] = with_name_and_comment(&world[0], name(new_name), None);
        match (mention, retarget_to) {
            (None, _) => {
                assert_eq!(result, Ok(()), "{}", context());
                assert_eq!(direct, expected, "{}", context());
                false
            }
            (Some(_), Some(new_text)) => {
                assert_eq!(result, Ok(()), "{}", context());
                expected[1] = type_site_world(site, &new_text);
                assert_eq!(direct, expected, "{}", context());
                true
            }
            (Some(_), None) => {
                let (entity, field) = site.field();
                assert_eq!(
                    result,
                    Err(ApplySchemaError::UnsupportedRename {
                        entity: entity.into(),
                        field: field.into(),
                    }),
                    "{}",
                    context()
                );
                assert_eq!(direct, world, "{}", context());
                false
            }
        }
    }

    fn drive_schema_rename_sql_range() -> SchemaRenameTally {
        let new_names = schema_rename_new_names();
        let mut rotation = 0usize;
        let mut tally = SchemaRenameTally::default();
        for (old, spellings) in schema_rename_old_names() {
            let mut next_new_name = || loop {
                rotation += 1;
                let candidate = &new_names[rotation % new_names.len()];
                if *candidate != old {
                    break candidate.clone();
                }
            };
            for populated in [false, true] {
                for site in SQL_SITES {
                    for (spelled, names_old) in &spellings {
                        let mut mentions = sql_mention_texts(spelled);
                        if *names_old
                            && spelled == &old
                            && let Some(escaped) = backslash_spelled(&old)
                        {
                            mentions.push(format!("nextval(E'{escaped}.seq')"));
                        }
                        for text in mentions {
                            let refused = *names_old;
                            drive_schema_rename_sql(
                                &old,
                                populated,
                                site,
                                &text,
                                refused,
                                &next_new_name(),
                            );
                            if refused {
                                tally.mention_refused += 1;
                            } else {
                                tally.non_mention_committed += 1;
                            }
                        }
                        for text in sql_non_mention_texts(spelled, &old) {
                            drive_schema_rename_sql(
                                &old,
                                populated,
                                site,
                                &text,
                                false,
                                &next_new_name(),
                            );
                            tally.non_mention_committed += 1;
                        }
                        if *names_old {
                            for text in sql_malformed_mention_texts(spelled, &old) {
                                drive_schema_rename_sql(
                                    &old,
                                    populated,
                                    site,
                                    &text,
                                    true,
                                    &next_new_name(),
                                );
                                tally.malformed_mention_refused += 1;
                            }
                        }
                    }
                    for text in sql_malformed_unrelated_texts() {
                        drive_schema_rename_sql(
                            &old,
                            populated,
                            site,
                            &text,
                            populated,
                            &next_new_name(),
                        );
                        if populated {
                            tally.malformed_populated_refused += 1;
                        } else {
                            tally.malformed_unrelated_committed += 1;
                        }
                    }
                }
            }
        }
        tally
    }

    /// `dataType` texts around the spelled schema: the text, the part after
    /// the qualifier when the text qualifies the old schema, and whether it
    /// does (`Some(None)` for a qualifier with whitespace before the rest).
    fn type_texts(
        spelled: &str,
        old: &str,
        names_old: bool,
    ) -> Vec<(String, Option<Option<String>>)> {
        let mention = |rest: &str| -> (String, Option<Option<String>>) {
            (
                format!("{spelled}.{rest}"),
                names_old.then(|| Some(rest.to_owned())),
            )
        };
        let spaced = |text: String| -> (String, Option<Option<String>>) {
            (text, names_old.then_some(None))
        };
        vec![
            mention("t"),
            mention("t[]"),
            mention("t[][]"),
            mention("t(3)"),
            mention("\"Mixed Case\""),
            mention("\"Mixed Case\"[]"),
            mention("numeric_like(10, 2)"),
            spaced(format!("{spelled} . t")),
            spaced(format!("{spelled} .t[]")),
            mention(" t"),
            ("integer".into(), None),
            ("numeric(10, 2)".into(), None),
            ("character varying(10)[]".into(), None),
            ("timestamp(3) with time zone".into(), None),
            (format!("{}.t", with_name_suffix(spelled, "x")), None),
            (format!("{}.t", with_name_prefix(spelled, "x_")), None),
            (format!("other.{spelled}"), None),
            (format!("other.{spelled}[]"), None),
            (spelled.to_owned(), None),
            (quoted_identifier(&format!("{old}.t")), None),
        ]
    }

    fn drive_schema_rename_type_range() -> SchemaRenameTally {
        let new_names = schema_rename_new_names();
        let mut rotation = 0usize;
        let mut tally = SchemaRenameTally::default();
        for (old, spellings) in schema_rename_old_names() {
            let candidates: Vec<&String> = new_names.iter().filter(|name| **name != old).collect();
            for populated in [false, true] {
                for site in TYPE_SITES {
                    for (spelled, names_old) in &spellings {
                        for (text, mention) in type_texts(spelled, &old, *names_old) {
                            let mention_view = mention.as_ref().map(|rest| rest.as_deref());
                            // A mention retargets or is refused depending on
                            // the new name, so the empty schema's retargeting
                            // sites cross every new name; every other case
                            // rotates through them.
                            let crossed: Vec<&String> =
                                if mention.is_some() && site.retargets() && !populated {
                                    candidates.clone()
                                } else {
                                    rotation += 1;
                                    vec![candidates[rotation % candidates.len()]]
                                };
                            for new_name in crossed {
                                let retargeted = drive_schema_rename_type(
                                    &old,
                                    populated,
                                    site,
                                    &text,
                                    mention_view,
                                    new_name,
                                );
                                if mention.is_none() {
                                    tally.type_non_mention_committed += 1;
                                } else if retargeted {
                                    tally.type_retargeted += 1;
                                } else {
                                    tally.type_refused += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        tally
    }

    /// Write the model as a project and load it back, returning the loaded
    /// schemas.
    fn write_and_load(schemas: &[SchemaModel], extensions: &[Extension]) -> Vec<SchemaModel> {
        let layout = crate::layout::LayoutSnapshot::new();
        let file_set = crate::project::write_project(&crate::project::ProjectWriteInput::new(
            schemas, extensions, &layout,
        ))
        .expect("write_project must accept the renamed model");
        let manifest: serde_json::Value = serde_json::from_str(file_set.manifest()).unwrap();
        let layout_value: serde_json::Value = serde_json::from_str(file_set.layout()).unwrap();
        let schema_files: std::collections::HashMap<String, serde_json::Value> = file_set
            .schemas()
            .iter()
            .map(|f| {
                (
                    f.path().to_string(),
                    serde_json::from_str(f.contents()).unwrap(),
                )
            })
            .collect();
        crate::project::load_project(manifest, &schema_files, layout_value)
            .expect("the renamed model must load")
            .schemas()
            .to_vec()
    }

    fn refused_through_service(
        world: Vec<SchemaModel>,
        old: &str,
        new_name: &str,
        entity: &str,
        field: &str,
    ) {
        let mut service = crate::editing::EditOperationService::new(world.clone(), vec![]);
        let error = service
            .apply(&schema_rename_operation(old, new_name))
            .unwrap_err();
        let crate::editing::CommitError::Invalid(report) = error else {
            panic!("expected a field diagnostic for {old:?} -> {new_name:?}")
        };
        assert_eq!(
            report.diagnostics()[0].kind(),
            &crate::editing::DiagnosticKind::UnsupportedRename {
                entity: entity.into(),
                field: field.into(),
            },
            "{old:?} -> {new_name:?}"
        );
        assert_eq!(service.schemas(), world, "{old:?} -> {new_name:?}");
        assert!(!service.can_undo(), "{old:?} -> {new_name:?}");
    }

    #[test]
    fn schema_rename_retargets_extension_typed_columns_of_an_otherwise_empty_schema() {
        let users = simple_table(
            "tbl_users",
            "users",
            vec![
                Column::new(
                    id("col_email"),
                    name("email"),
                    data_type("public.citext"),
                    None,
                    false,
                    ColumnGenerationRule::None,
                    None,
                ),
                Column::new(
                    id("col_tags"),
                    name("tags"),
                    data_type("public.citext[]"),
                    None,
                    false,
                    ColumnGenerationRule::None,
                    None,
                ),
            ],
        );
        let view = View::new(
            id("vw_emails"),
            name("emails"),
            vec![ViewColumn::new(
                name("email"),
                data_type("public.citext"),
                None,
            )],
            Definition::new("SELECT email FROM app.users").unwrap(),
            vec![],
            None,
            false,
            false,
            None,
        );
        let app = with_views(&schema_with_table("sch_app", "app", users), vec![view]);
        let original = vec![empty_schema_model("sch_old", "public", None), app];
        let extensions = vec![simple_extension("ext_citext", "citext", "1.6")];
        let mut service =
            crate::editing::EditOperationService::new(original.clone(), extensions.clone());
        service
            .apply(&schema_rename_operation("public", "extensions"))
            .expect("extension-typed columns of an empty schema must retarget, not stay stale");
        let renamed = service.schemas().to_vec();
        let users = &renamed[1].tables()[0];
        assert_eq!(users.columns()[0].data_type().as_str(), "extensions.citext");
        assert_eq!(
            users.columns()[1].data_type().as_str(),
            "extensions.citext[]"
        );
        assert_eq!(
            renamed[1].views()[0].columns()[0].data_type().as_str(),
            "extensions.citext"
        );
        assert_eq!(
            service.extensions()[0].install_schema().qualified_name(),
            "extensions"
        );
        let mut loaded = write_and_load(&renamed, service.extensions());
        let mut written = renamed.clone();
        loaded.sort_by(|a, b| a.name().as_str().cmp(b.name().as_str()));
        written.sort_by(|a, b| a.name().as_str().cmp(b.name().as_str()));
        assert_eq!(loaded, written);
        let renamed_extensions = service.extensions().to_vec();
        assert!(service.undo());
        assert_eq!(service.schemas(), original);
        assert_eq!(service.extensions(), extensions);
        assert!(service.redo());
        assert_eq!(service.schemas(), renamed);
        assert_eq!(service.extensions(), renamed_extensions);
    }

    #[test]
    fn schema_rename_refuses_unmodeled_types_it_cannot_retarget() {
        for (site, entity, field) in [
            (TypeSite::DomainBase, "dom", "baseType"),
            (
                TypeSite::CompositeAttribute,
                "comp",
                "attributes[0].dataType",
            ),
            (TypeSite::FunctionArgument, "fn", "arguments[0].dataType"),
            (TypeSite::FunctionReturn, "fn", "returnType"),
            (TypeSite::ProcedureArgument, "proc", "arguments[0].dataType"),
        ] {
            refused_through_service(
                vec![
                    old_schema_world("public", false),
                    type_site_world(site, "public.citext"),
                ],
                "public",
                "extensions",
                entity,
                field,
            );
        }
        for new_name in ["Extensions", "select", "with space"] {
            refused_through_service(
                vec![
                    old_schema_world("public", false),
                    type_site_world(TypeSite::TableColumn, "public.citext"),
                ],
                "public",
                new_name,
                "col",
                "dataType",
            );
        }
    }

    #[test]
    fn schema_rename_refuses_sql_qualifying_an_unmodeled_object_of_the_renamed_schema() {
        use SqlSite::*;
        let call = "util.f()";
        let mut rows: Vec<(&str, SqlSite, &str)> = vec![
            ("util", ColumnDefault, "util.next_code()"),
            ("util", ColumnGenerated, "util.next_code()"),
            ("util", CheckExpression, "code OPERATOR(util.~) 'x'::text"),
            ("util", CheckExpression, "(code)::util.t IS NOT NULL"),
            ("util", ColumnDefault, "nextval('util.seq'::regclass)"),
            ("util", ColumnDefault, "\"util\".f()"),
            ("util", ColumnDefault, "UTIL.f()"),
            ("My Util", ColumnDefault, "\"My Util\".f()"),
            ("a\"b", ColumnDefault, "\"a\"\"b\".f()"),
            ("σς", ColumnDefault, "ΣΣ.f()"),
        ];
        for site in [
            PolicyUsing,
            PolicyWithCheck,
            IndexPredicate,
            IndexExpression,
            ExclusionPredicate,
            ExclusionElementExpression,
            TriggerWhen,
            PartitionKey,
            DomainDefault,
            DomainCheck,
            FunctionArgumentDefault,
            FunctionBody,
            ProcedureArgumentDefault,
            ProcedureBody,
            ViewDefinition,
            MatviewDefinition,
            MatviewIndexPredicate,
            MatviewIndexExpression,
        ] {
            rows.push(("util", site, call));
        }
        for (old, site, text) in rows {
            let (entity, field) = sql_site_field(site);
            refused_through_service(
                vec![old_schema_world(old, false), sql_site_world(site, text)],
                old,
                "renamed",
                entity,
                field,
            );
        }
    }

    #[test]
    fn schema_rename_commits_sql_that_does_not_qualify_the_renamed_schema() {
        for text in [
            "utilx.f()",
            "'util.f()'",
            "-- util.f",
            "$$util.f$$",
            "\"util.f\"",
            "util + 1",
        ] {
            let world = vec![
                old_schema_world("util", false),
                sql_site_world(SqlSite::ColumnDefault, text),
            ];
            let mut service = crate::editing::EditOperationService::new(world.clone(), vec![]);
            service
                .apply(&schema_rename_operation("util", "renamed"))
                .unwrap_or_else(|error| panic!("{text:?}: {error:?}"));
            let mut expected = world.clone();
            expected[0] = with_name_and_comment(&world[0], name("renamed"), None);
            assert_eq!(service.schemas(), expected, "{text:?}");
        }
        // Renaming a table of `app` is not a rename of `util`, and not of
        // `app` either: SQL qualified by either schema, naming nothing the
        // table owns, commits.
        for default in ["util.next_code()", "app.next_code()"] {
            let world = vec![
                old_schema_world("util", false),
                sql_site_world(SqlSite::ColumnDefault, default),
            ];
            let mut service = crate::editing::EditOperationService::new(world.clone(), vec![]);
            let default_column = Column::new(
                id("col"),
                name("c"),
                data_type("integer"),
                None,
                false,
                ColumnGenerationRule::DefaultExpression(default.into()),
                None,
            );
            service
                .apply(&table_update(
                    "tbl",
                    "app",
                    simple_table("tbl", "orders", vec![default_column]),
                ))
                .unwrap_or_else(|error| panic!("{default:?}: {error:?}"));
            assert_eq!(service.schemas()[1].tables()[0].name().as_str(), "orders");
        }
    }

    #[test]
    fn schema_rename_of_an_empty_schema_ignores_malformed_text_that_cannot_name_it() {
        let world = vec![
            old_schema_world("util", false),
            sql_site_world(SqlSite::CheckExpression, "code > 0 /* never closed"),
        ];
        let mut service = crate::editing::EditOperationService::new(world.clone(), vec![]);
        service
            .apply(&schema_rename_operation("util", "renamed"))
            .expect("malformed text without a segment of the old name cannot name it");
        assert_eq!(service.schemas()[0].name().as_str(), "renamed");
    }

    #[test]
    fn schema_rename_refuses_malformed_text_that_may_name_the_old_schema() {
        refused_through_service(
            vec![
                old_schema_world("util", false),
                sql_site_world(SqlSite::CheckExpression, "code > 0 /* UTIL.f("),
            ],
            "util",
            "renamed",
            "con",
            "expression",
        );
    }

    #[test]
    fn schema_rename_scans_unqualified_mentions_when_the_schema_has_modeled_objects() {
        // Schema `util` holds function `f`; its own table's default calls
        // `f()` unqualified, a call PostgreSQL resolves through the schema
        // itself. The text names no segment of `util`, so a pre-filter that
        // ran in this world would let it through.
        let util = with_tables(
            &old_schema_world("util", true),
            vec![simple_table(
                "old_tbl",
                "t",
                vec![Column::new(
                    id("old_col"),
                    name("c"),
                    data_type("integer"),
                    None,
                    false,
                    ColumnGenerationRule::DefaultExpression("f()".into()),
                    None,
                )],
            )],
        );
        refused_through_service(
            vec![util],
            "util",
            "renamed",
            "old_col",
            "defaultExpression",
        );
    }

    #[test]
    fn schema_rename_verdicts_match_the_lexical_oracle_over_the_driven_sql_range() {
        let tally = drive_schema_rename_sql_range();
        assert!(
            tally.sql_cases() >= 5_000,
            "{} sql cases",
            tally.sql_cases()
        );
        // Every mention shape, in the empty schema where the pre-filter is
        // consulted and in the populated one where it is not.
        assert!(tally.mention_refused >= 3_000, "{}", tally.mention_refused);
        assert!(tally.non_mention_committed >= 2_000);
        // The lockout count: refusals caused by malformed text that names
        // nothing of the old schema, in a schema with no modeled entity.
        assert!(tally.malformed_unrelated_committed >= 1_000);
        assert!(tally.malformed_populated_refused >= 1_000);
        assert!(tally.malformed_mention_refused >= 1_000);
    }

    #[test]
    fn schema_rename_retargets_or_refuses_every_data_type_over_the_driven_range() {
        let tally = drive_schema_rename_type_range();
        assert!(
            tally.type_cases() >= 3_000,
            "{} type cases",
            tally.type_cases()
        );
        assert!(tally.type_retargeted >= 1_000, "{}", tally.type_retargeted);
        assert!(tally.type_refused >= 1_000, "{}", tally.type_refused);
        assert!(tally.type_non_mention_committed >= 1_000);
    }
}
