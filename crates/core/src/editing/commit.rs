//! C4 `EditOperationService.apply`: validate → apply to a candidate →
//! commit exactly one ADR-011 snapshot (`specs/model-editing/tasks.md`
//! task 15).
//!
//! There is no wrapping C4 `Model` type. Live state is the
//! [`SchemaModel`] list plus the database-scoped [`Extension`] list.
//! Snapshot `T` is that same pair ([`ModelSnapshot`]); layout is not
//! joined here — `LayoutSnapshot` lives under `crate::layout` and
//! pairing it with the model is a later consumer (task 23 / the
//! existing undo-history UI). [`crate::workspace_state::WorkspaceState`]
//! is a stamp placeholder and is not this snapshot `T`.
//!
//! [`crate::history::History`] is reused, not reimplemented. The service
//! constructs with a baseline snapshot so the first successful apply
//! pushes exactly once and undo restores the pre-edit state.

use thiserror::Error;

use crate::history::History;
use crate::model::{Extension, ObjectName, SchemaModel, Table};

use super::apply::{
    ApplyCompositeError, ApplyConstraintError, ApplyDomainError, ApplyEnumError,
    ApplyExtensionError, ApplyFunctionError, ApplyIndexError, ApplyMaterializedViewError,
    ApplyPartitionError, ApplyProcedureError, ApplyRlsPolicyError, ApplySchemaError,
    ApplySequenceError, ApplyTableColumnError, ApplyTriggerError, ApplyViewError, apply_column,
    apply_composite, apply_constraint, apply_domain, apply_enum, apply_extension, apply_function,
    apply_index, apply_materialized_view, apply_partition, apply_procedure, apply_rls_policy,
    apply_schema, apply_sequence, apply_table, apply_trigger, apply_view,
};
use super::catalog::{EditOperation, EntityDraft, EntityKind, EntityRef};
use super::impact::cascade;
use super::validation::{
    FieldPath, ValidationReport, validate_contradictory_definitions, validate_identifier,
    validate_name_uniqueness,
};

/// C4 `SnapshotId` — identity of one committed ADR-011 snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SnapshotId(u64);

impl SnapshotId {
    /// The raw counter value. Baseline is `0`; each successful apply
    /// mints the next integer.
    pub fn value(self) -> u64 {
        self.0
    }
}

/// C4 `CommitOutcome`: the snapshot just committed and the entities
/// FR-003 / model-change notification will refresh.
#[derive(Debug, Clone, PartialEq)]
pub struct CommitOutcome {
    snapshot_id: SnapshotId,
    changed: Vec<EntityRef>,
}

impl CommitOutcome {
    pub fn snapshot_id(&self) -> SnapshotId {
        self.snapshot_id
    }

    pub fn changed(&self) -> &[EntityRef] {
        &self.changed
    }
}

/// The real in-memory model stored in [`History`]: schemas plus
/// database-scoped extensions. Not a C4 `Model`.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelSnapshot {
    id: SnapshotId,
    schemas: Vec<SchemaModel>,
    extensions: Vec<Extension>,
}

impl ModelSnapshot {
    pub fn id(&self) -> SnapshotId {
        self.id
    }

    pub fn schemas(&self) -> &[SchemaModel] {
        &self.schemas
    }

    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }
}

/// Failures from [`EditOperationService::apply`]. Validation failures
/// carry the C4 [`ValidationReport`]. Apply-function errors
/// (`*NotFound`, wrong kind) are typed so they stay machine-readable
/// (docs/standards/logging-errors.md); the candidate is discarded and
/// live state is not mutated.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum CommitError {
    #[error("edit failed validation")]
    Invalid(ValidationReport),
    #[error(transparent)]
    Schema(#[from] ApplySchemaError),
    #[error(transparent)]
    TableColumn(#[from] ApplyTableColumnError),
    #[error(transparent)]
    Constraint(#[from] ApplyConstraintError),
    #[error(transparent)]
    Index(#[from] ApplyIndexError),
    #[error(transparent)]
    View(#[from] ApplyViewError),
    #[error(transparent)]
    MaterializedView(#[from] ApplyMaterializedViewError),
    #[error(transparent)]
    Function(#[from] ApplyFunctionError),
    #[error(transparent)]
    Procedure(#[from] ApplyProcedureError),
    #[error(transparent)]
    Trigger(#[from] ApplyTriggerError),
    #[error(transparent)]
    Sequence(#[from] ApplySequenceError),
    #[error(transparent)]
    Enum(#[from] ApplyEnumError),
    #[error(transparent)]
    Domain(#[from] ApplyDomainError),
    #[error(transparent)]
    Composite(#[from] ApplyCompositeError),
    #[error(transparent)]
    Extension(#[from] ApplyExtensionError),
    #[error(transparent)]
    Partition(#[from] ApplyPartitionError),
    #[error(transparent)]
    RlsPolicy(#[from] ApplyRlsPolicyError),
    /// Delete of a missing target, an ambiguous function/procedure
    /// overload, or an extension that is not in the list — cascade /
    /// retain would be a no-op, so this seam does not push a snapshot.
    #[error("delete of {kind:?} {name} did not apply")]
    DeleteNoOp { kind: EntityKind, name: String },
}

/// C4 `EditOperationService`: owns live schemas + extensions and a
/// [`History`] of [`ModelSnapshot`].
#[derive(Debug, Clone)]
pub struct EditOperationService {
    schemas: Vec<SchemaModel>,
    extensions: Vec<Extension>,
    history: History<ModelSnapshot>,
    next_snapshot_id: u64,
}

impl EditOperationService {
    /// Live state plus a baseline snapshot so the first successful
    /// apply pushes exactly once and undo restores this pre-edit state.
    pub fn new(schemas: Vec<SchemaModel>, extensions: Vec<Extension>) -> Self {
        let baseline = ModelSnapshot {
            id: SnapshotId(0),
            schemas: schemas.clone(),
            extensions: extensions.clone(),
        };
        let mut history = History::new();
        history.push(baseline);
        Self {
            schemas,
            extensions,
            history,
            next_snapshot_id: 1,
        }
    }

    pub fn schemas(&self) -> &[SchemaModel] {
        &self.schemas
    }

    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    pub fn history(&self) -> &History<ModelSnapshot> {
        &self.history
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// C4 `EditOperationService.apply`: validate → apply to a candidate
    /// → commit exactly one ADR-011 snapshot.
    pub fn apply(&mut self, operation: &EditOperation) -> Result<CommitOutcome, CommitError> {
        let report = ValidationReport::compose([
            identifier_report(operation),
            validate_name_uniqueness(&self.schemas, &self.extensions, operation),
            validate_contradictory_definitions(&self.schemas, operation),
        ]);
        if !report.is_valid() {
            return Err(CommitError::Invalid(report));
        }

        let mut candidate_schemas = self.schemas.clone();
        let mut candidate_extensions = self.extensions.clone();
        let changed =
            apply_to_candidate(&mut candidate_schemas, &mut candidate_extensions, operation)
                .map_err(|error| match error {
                    CommitError::Schema(ApplySchemaError::UnsupportedRename { entity, field })
                    | CommitError::TableColumn(ApplyTableColumnError::UnsupportedRename {
                        entity,
                        field,
                    })
                    | CommitError::Partition(ApplyPartitionError::UnsupportedRename {
                        entity,
                        field,
                    })
                    | CommitError::View(ApplyViewError::UnsupportedRename { entity, field })
                    | CommitError::MaterializedView(
                        ApplyMaterializedViewError::UnsupportedRename { entity, field },
                    )
                    | CommitError::Function(ApplyFunctionError::UnsupportedRename {
                        entity,
                        field,
                    })
                    | CommitError::Procedure(ApplyProcedureError::UnsupportedRename {
                        entity,
                        field,
                    })
                    | CommitError::Sequence(ApplySequenceError::UnsupportedRename {
                        entity,
                        field,
                    })
                    | CommitError::Enum(ApplyEnumError::UnsupportedRename { entity, field })
                    | CommitError::Domain(ApplyDomainError::UnsupportedRename { entity, field })
                    | CommitError::Composite(ApplyCompositeError::UnsupportedRename {
                        entity,
                        field,
                    }) => {
                        CommitError::Invalid(super::validation::unsupported_rename(entity, field))
                    }
                    other => other,
                })?;

        self.schemas = candidate_schemas;
        self.extensions = candidate_extensions;
        let snapshot_id = SnapshotId(self.next_snapshot_id);
        self.next_snapshot_id += 1;
        self.history.push(ModelSnapshot {
            id: snapshot_id,
            schemas: self.schemas.clone(),
            extensions: self.extensions.clone(),
        });
        Ok(CommitOutcome {
            snapshot_id,
            changed,
        })
    }

    /// Restore the previous snapshot into live schemas + extensions.
    pub fn undo(&mut self) -> bool {
        let Some(snapshot) = self.history.undo() else {
            return false;
        };
        self.schemas = snapshot.schemas.clone();
        self.extensions = snapshot.extensions.clone();
        true
    }

    /// Restore the next snapshot into live schemas + extensions.
    pub fn redo(&mut self) -> bool {
        let Some(snapshot) = self.history.redo() else {
            return false;
        };
        self.schemas = snapshot.schemas.clone();
        self.extensions = snapshot.extensions.clone();
        true
    }
}

fn identifier_report(operation: &EditOperation) -> ValidationReport {
    ValidationReport::compose(
        identifier_names(operation)
            .into_iter()
            .map(|(field, value)| validate_identifier(&field, value)),
    )
}

fn identifier_names(operation: &EditOperation) -> Vec<(String, &str)> {
    match operation {
        EditOperation::Create(draft) | EditOperation::Update { draft, .. } => {
            draft_identifier_names(draft)
        }
        EditOperation::Delete(_) => Vec::new(),
    }
}

fn push_ident<'a>(out: &mut Vec<(String, &'a str)>, path: FieldPath, name: &'a ObjectName) {
    out.push((path.to_string(), name.as_str()));
}

fn draft_identifier_names(draft: &EntityDraft) -> Vec<(String, &str)> {
    let mut names = Vec::new();
    match draft {
        EntityDraft::Schema(schema) => {
            push_ident(&mut names, FieldPath::new("name"), schema.name());
        }
        EntityDraft::Table { table, .. }
        | EntityDraft::Partition {
            partition: table, ..
        } => {
            table_identifier_names(&mut names, table);
        }
        EntityDraft::Column { column, .. } => {
            push_ident(&mut names, FieldPath::new("name"), column.name());
        }
        EntityDraft::Constraint { constraint, .. } => {
            push_ident(&mut names, FieldPath::new("name"), constraint.name());
        }
        EntityDraft::Index { index, .. } => {
            push_ident(&mut names, FieldPath::new("name"), index.name());
        }
        EntityDraft::View { view, .. } => {
            push_ident(&mut names, FieldPath::new("name"), view.name());
            for (index, column) in view.columns().iter().enumerate() {
                push_ident(
                    &mut names,
                    FieldPath::new("columns").at(index).field("name"),
                    column.name(),
                );
            }
        }
        EntityDraft::MaterializedView {
            materialized_view, ..
        } => {
            push_ident(&mut names, FieldPath::new("name"), materialized_view.name());
            for (index, column) in materialized_view.columns().iter().enumerate() {
                push_ident(
                    &mut names,
                    FieldPath::new("columns").at(index).field("name"),
                    column.name(),
                );
            }
            for (index, index_def) in materialized_view.indexes().iter().enumerate() {
                push_ident(
                    &mut names,
                    FieldPath::new("indexes").at(index).field("name"),
                    index_def.name(),
                );
            }
        }
        EntityDraft::Function { function, .. } => {
            push_ident(&mut names, FieldPath::new("name"), function.name());
            for (index, argument) in function.arguments().iter().enumerate() {
                if let Some(name) = argument.name() {
                    push_ident(
                        &mut names,
                        FieldPath::new("arguments").at(index).field("name"),
                        name,
                    );
                }
            }
        }
        EntityDraft::Procedure { procedure, .. } => {
            push_ident(&mut names, FieldPath::new("name"), procedure.name());
            for (index, argument) in procedure.arguments().iter().enumerate() {
                if let Some(name) = argument.name() {
                    push_ident(
                        &mut names,
                        FieldPath::new("arguments").at(index).field("name"),
                        name,
                    );
                }
            }
        }
        EntityDraft::Trigger { trigger, .. } => {
            push_ident(&mut names, FieldPath::new("name"), trigger.name());
        }
        EntityDraft::Sequence { sequence, .. } => {
            push_ident(&mut names, FieldPath::new("name"), sequence.name());
        }
        EntityDraft::Enum { enum_type, .. } => {
            push_ident(&mut names, FieldPath::new("name"), enum_type.name());
        }
        EntityDraft::Domain { domain_type, .. } => {
            push_ident(&mut names, FieldPath::new("name"), domain_type.name());
            for (index, check) in domain_type.check_constraints().iter().enumerate() {
                if let Some(name) = check.name() {
                    push_ident(
                        &mut names,
                        FieldPath::new("checkConstraints").at(index).field("name"),
                        name,
                    );
                }
            }
        }
        EntityDraft::Composite { composite_type, .. } => {
            push_ident(&mut names, FieldPath::new("name"), composite_type.name());
            for (index, attribute) in composite_type.attributes().iter().enumerate() {
                push_ident(
                    &mut names,
                    FieldPath::new("attributes").at(index).field("name"),
                    attribute.name(),
                );
            }
        }
        EntityDraft::Extension(extension) => {
            push_ident(&mut names, FieldPath::new("name"), extension.name());
        }
        EntityDraft::RlsPolicy { policy, .. } => {
            push_ident(&mut names, FieldPath::new("name"), policy.name());
        }
    }
    names
}

fn table_identifier_names<'a>(names: &mut Vec<(String, &'a str)>, table: &'a Table) {
    push_ident(names, FieldPath::new("name"), table.name());
    for (index, column) in table.columns().iter().enumerate() {
        push_ident(
            names,
            FieldPath::new("columns").at(index).field("name"),
            column.name(),
        );
    }
    for (index, constraint) in table.constraints().iter().enumerate() {
        push_ident(
            names,
            FieldPath::new("constraints").at(index).field("name"),
            constraint.name(),
        );
    }
    for (index, index_def) in table.indexes().iter().enumerate() {
        push_ident(
            names,
            FieldPath::new("indexes").at(index).field("name"),
            index_def.name(),
        );
    }
    for (index, policy) in table.rls_policies().iter().enumerate() {
        push_ident(
            names,
            FieldPath::new("rlsPolicies").at(index).field("name"),
            policy.name(),
        );
    }
    for (index, trigger) in table.triggers().iter().enumerate() {
        push_ident(
            names,
            FieldPath::new("triggers").at(index).field("name"),
            trigger.name(),
        );
    }
}

fn apply_to_candidate(
    schemas: &mut Vec<SchemaModel>,
    extensions: &mut Vec<Extension>,
    operation: &EditOperation,
) -> Result<Vec<EntityRef>, CommitError> {
    match operation {
        EditOperation::Create(draft) => {
            apply_create_or_update(schemas, extensions, operation)?;
            Ok(vec![entity_ref_for_draft(draft)])
        }
        EditOperation::Update { target, draft } => {
            apply_create_or_update(schemas, extensions, operation)?;
            Ok(changed_for_update(target, draft))
        }
        EditOperation::Delete(target) => apply_delete(schemas, extensions, target),
    }
}

fn changed_for_update(target: &EntityRef, draft: &EntityDraft) -> Vec<EntityRef> {
    let after = entity_ref_for_draft(draft);
    if after == *target {
        vec![after]
    } else {
        vec![target.clone(), after]
    }
}

fn apply_delete(
    schemas: &mut Vec<SchemaModel>,
    extensions: &mut Vec<Extension>,
    target: &EntityRef,
) -> Result<Vec<EntityRef>, CommitError> {
    if target.kind() == EntityKind::Extension {
        let before = extensions.len();
        extensions.retain(|extension| !extension_matches(extension, target));
        if extensions.len() == before {
            return Err(CommitError::DeleteNoOp {
                kind: target.kind(),
                name: target.name().as_str().to_string(),
            });
        }
        return Ok(vec![target.clone()]);
    }
    let changed = cascade(schemas, target);
    if changed.is_empty() {
        return Err(CommitError::DeleteNoOp {
            kind: target.kind(),
            name: target.name().as_str().to_string(),
        });
    }
    Ok(changed)
}

fn apply_create_or_update(
    schemas: &mut Vec<SchemaModel>,
    extensions: &mut Vec<Extension>,
    operation: &EditOperation,
) -> Result<(), CommitError> {
    match operation.kind() {
        EntityKind::Schema => {
            let rename = match operation {
                EditOperation::Update {
                    draft: EntityDraft::Schema(draft),
                    ..
                } => schemas
                    .iter()
                    .find(|schema| schema.id() == draft.id())
                    .map(|schema| (schema.name().clone(), draft.name().clone())),
                _ => None,
            };
            apply_schema(schemas, operation)?;
            if let Some((old, new)) = rename {
                super::rename::schema_extensions(extensions, &old, &new);
            }
        }
        EntityKind::Table => apply_table(schemas, operation)?,
        EntityKind::Column => apply_column(schemas, operation)?,
        EntityKind::Constraint => apply_constraint(schemas, operation)?,
        EntityKind::Index => apply_index(schemas, operation)?,
        EntityKind::View => apply_view(schemas, operation)?,
        EntityKind::MaterializedView => apply_materialized_view(schemas, operation)?,
        EntityKind::Function => apply_function(schemas, operation)?,
        EntityKind::Procedure => apply_procedure(schemas, operation)?,
        EntityKind::Trigger => apply_trigger(schemas, operation)?,
        EntityKind::Sequence => apply_sequence(schemas, operation)?,
        EntityKind::Enum => apply_enum(schemas, operation)?,
        EntityKind::Domain => apply_domain(schemas, operation)?,
        EntityKind::Composite => apply_composite(schemas, operation)?,
        EntityKind::Extension => apply_extension(extensions, operation)?,
        EntityKind::Partition => apply_partition(schemas, operation)?,
        EntityKind::RlsPolicy => apply_rls_policy(schemas, operation)?,
    }
    Ok(())
}

fn entity_ref_for_draft(draft: &EntityDraft) -> EntityRef {
    match draft {
        EntityDraft::Schema(schema) => EntityRef::for_schema(schema.name().clone()),
        EntityDraft::Table { schema, table } => {
            EntityRef::new(schema.clone(), table.name().clone(), EntityKind::Table)
                .expect("table draft is schema-scoped")
        }
        EntityDraft::Column {
            schema,
            table,
            column,
        } => EntityRef::with_parent_table(
            schema.clone(),
            table.clone(),
            column.name().clone(),
            EntityKind::Column,
        )
        .expect("column draft is table-scoped"),
        EntityDraft::Constraint {
            schema,
            table,
            constraint,
        } => EntityRef::with_parent_table(
            schema.clone(),
            table.clone(),
            constraint.name().clone(),
            EntityKind::Constraint,
        )
        .expect("constraint draft is table-scoped"),
        EntityDraft::Index {
            schema,
            table,
            index,
        } => EntityRef::with_parent_table(
            schema.clone(),
            table.clone(),
            index.name().clone(),
            EntityKind::Index,
        )
        .expect("index draft is table-scoped"),
        EntityDraft::View { schema, view } => {
            EntityRef::new(schema.clone(), view.name().clone(), EntityKind::View)
                .expect("view draft is schema-scoped")
        }
        EntityDraft::MaterializedView {
            schema,
            materialized_view,
        } => EntityRef::new(
            schema.clone(),
            materialized_view.name().clone(),
            EntityKind::MaterializedView,
        )
        .expect("materialized-view draft is schema-scoped"),
        EntityDraft::Function { schema, function } => EntityRef::new(
            schema.clone(),
            function.name().clone(),
            EntityKind::Function,
        )
        .expect("function draft is schema-scoped"),
        EntityDraft::Procedure { schema, procedure } => EntityRef::new(
            schema.clone(),
            procedure.name().clone(),
            EntityKind::Procedure,
        )
        .expect("procedure draft is schema-scoped"),
        EntityDraft::Trigger {
            schema,
            table,
            trigger,
        } => EntityRef::with_parent_table(
            schema.clone(),
            table.clone(),
            trigger.name().clone(),
            EntityKind::Trigger,
        )
        .expect("trigger draft is table-scoped"),
        EntityDraft::Sequence { schema, sequence } => EntityRef::new(
            schema.clone(),
            sequence.name().clone(),
            EntityKind::Sequence,
        )
        .expect("sequence draft is schema-scoped"),
        EntityDraft::Enum { schema, enum_type } => {
            EntityRef::new(schema.clone(), enum_type.name().clone(), EntityKind::Enum)
                .expect("enum draft is schema-scoped")
        }
        EntityDraft::Domain {
            schema,
            domain_type,
        } => EntityRef::new(
            schema.clone(),
            domain_type.name().clone(),
            EntityKind::Domain,
        )
        .expect("domain draft is schema-scoped"),
        EntityDraft::Composite {
            schema,
            composite_type,
        } => EntityRef::new(
            schema.clone(),
            composite_type.name().clone(),
            EntityKind::Composite,
        )
        .expect("composite draft is schema-scoped"),
        EntityDraft::Extension(extension) => {
            let schema = ObjectName::new(extension.install_schema().qualified_name())
                .expect("install schema is a non-blank Reference");
            EntityRef::new(schema, extension.name().clone(), EntityKind::Extension)
                .expect("extension draft is not table-scoped")
        }
        EntityDraft::Partition {
            schema,
            parent_table,
            partition,
        } => EntityRef::with_parent_table(
            schema.clone(),
            parent_table.clone(),
            partition.name().clone(),
            EntityKind::Partition,
        )
        .expect("partition draft is table-scoped"),
        EntityDraft::RlsPolicy {
            schema,
            table,
            policy,
        } => EntityRef::with_parent_table(
            schema.clone(),
            table.clone(),
            policy.name().clone(),
            EntityKind::RlsPolicy,
        )
        .expect("RLS-policy draft is table-scoped"),
    }
}

fn extension_matches(extension: &Extension, target: &EntityRef) -> bool {
    extension.name() == target.name()
        && extension.install_schema().qualified_name() == target.schema().as_str()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editing::{
        DiagnosticKind, EntityDraft, MAX_IDENTIFIER_BYTES, SchemaDraft, ValidationReport,
    };
    use crate::model::{
        Argument, ArgumentMode, Column, ColumnGenerationRule, Constraint, ConstraintKind, DataType,
        Deferrability, Definition, DeleteAction, EntityId, ExtensionVersion, Function, Language,
        MatchType, ObjectName, ParallelSafety, Reference, ReferentialAction, RoutineSecurity,
        RowSecurity, SourceCode, Table, View, ViewColumn, Volatility,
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

    fn empty_schema(schema_id: &str, schema_name: &str) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            None,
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

    fn schema_with_tables(schema_id: &str, schema_name: &str, tables: Vec<Table>) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            tables,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    fn table_with_fk(
        table_id: &str,
        table_name: &str,
        constraint_id: &str,
        constraint_name: &str,
        referenced: &str,
    ) -> Table {
        let fk = Constraint::new(
            id(constraint_id),
            name(constraint_name),
            ConstraintKind::ForeignKey {
                columns: vec!["id".into()],
                referenced_table: Reference::new(referenced, false).unwrap(),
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

    fn table_named<'a>(schemas: &'a [SchemaModel], schema: &str, table: &str) -> Option<&'a Table> {
        schemas
            .iter()
            .find(|candidate| candidate.name().as_str() == schema)
            .and_then(|candidate| {
                candidate
                    .tables()
                    .iter()
                    .find(|candidate_table| candidate_table.name().as_str() == table)
            })
    }

    fn constraint_names(table: &Table) -> Vec<&str> {
        table
            .constraints()
            .iter()
            .map(|constraint| constraint.name().as_str())
            .collect()
    }

    fn table_create(schema: &str, table: Table) -> EditOperation {
        EditOperation::Create(EntityDraft::Table {
            schema: name(schema),
            table,
        })
    }

    fn table_update(schema: &str, target_name: &str, table: Table) -> EditOperation {
        EditOperation::Update {
            target: EntityRef::new(name(schema), name(target_name), EntityKind::Table).unwrap(),
            draft: EntityDraft::Table {
                schema: name(schema),
                table,
            },
        }
    }

    fn schema_create(schema_id: &str, schema_name: &str) -> EditOperation {
        EditOperation::Create(EntityDraft::Schema(SchemaDraft::new(
            id(schema_id),
            name(schema_name),
            None,
        )))
    }

    fn expect_invalid(result: Result<CommitOutcome, CommitError>) -> ValidationReport {
        match result {
            Err(CommitError::Invalid(report)) => report,
            other => panic!("expected CommitError::Invalid, got {other:?}"),
        }
    }

    fn simple_extension(extension_id: &str, extension_name: &str) -> Extension {
        Extension::new(
            id(extension_id),
            name(extension_name),
            ExtensionVersion::new("1.0").unwrap(),
            true,
            Reference::new("public", false).unwrap(),
            None,
        )
    }

    #[test]
    fn failed_duplicate_name_does_not_mutate_model_or_history() {
        let schemas = vec![schema_with_tables(
            "sch_sales",
            "sales",
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
        )];
        let mut service = EditOperationService::new(schemas, Vec::new());
        let before_schemas = service.schemas().to_vec();
        let before_extensions = service.extensions().to_vec();
        let before_len = service.history().len();

        let report = expect_invalid(service.apply(&table_create(
            "sales",
            simple_table(
                "tbl_orders_dup",
                "orders",
                vec![simple_column("col_dup", "id")],
            ),
        )));

        assert!(!report.is_valid());
        assert!(
            report.diagnostics().iter().any(|diagnostic| matches!(
                diagnostic.kind(),
                DiagnosticKind::DuplicateName { .. }
            ))
        );
        assert_eq!(service.schemas(), before_schemas.as_slice());
        assert_eq!(service.extensions(), before_extensions.as_slice());
        assert_eq!(service.history().len(), before_len);
        assert!(!service.can_undo());
    }

    #[test]
    fn failed_identifier_does_not_mutate_model_or_history() {
        let mut service =
            EditOperationService::new(vec![empty_schema("sch_sales", "sales")], Vec::new());
        let before_schemas = service.schemas().to_vec();
        let before_len = service.history().len();
        let too_long = "a".repeat(MAX_IDENTIFIER_BYTES + 1);

        let report = expect_invalid(service.apply(&schema_create("sch_long", &too_long)));

        assert!(!report.is_valid());
        assert!(report.diagnostics().iter().any(|diagnostic| matches!(
            diagnostic.kind(),
            DiagnosticKind::IdentifierTooLong { .. }
        )));
        assert_eq!(service.schemas(), before_schemas.as_slice());
        assert_eq!(service.history().len(), before_len);
        assert!(!service.can_undo());
    }

    #[test]
    fn reserved_word_warning_still_commits() {
        let mut service = EditOperationService::new(Vec::new(), Vec::new());

        let outcome = service
            .apply(&schema_create("sch_select", "select"))
            .unwrap();

        assert_eq!(
            service.history().len(),
            2,
            "baseline plus one committed edit"
        );
        assert!(service.can_undo());
        assert_eq!(service.schemas().len(), 1);
        assert_eq!(service.schemas()[0].name().as_str(), "select");
        assert_eq!(outcome.changed().len(), 1);
        assert_eq!(outcome.changed()[0].kind(), EntityKind::Schema);
        assert_eq!(outcome.changed()[0].name().as_str(), "select");
    }

    #[test]
    fn successful_create_and_update_are_one_snapshot_each_and_undo_redo_restore() {
        let mut service =
            EditOperationService::new(vec![empty_schema("sch_sales", "sales")], Vec::new());
        let baseline = service.schemas().to_vec();

        let created = simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]);
        let create_outcome = service
            .apply(&table_create("sales", created.clone()))
            .unwrap();

        assert_eq!(service.history().len(), 2);
        assert!(!service.can_redo());
        assert!(table_named(service.schemas(), "sales", "orders").is_some());
        assert_eq!(create_outcome.changed().len(), 1);
        assert_eq!(create_outcome.changed()[0].name().as_str(), "orders");

        let renamed = simple_table(
            "tbl_orders",
            "invoices",
            vec![simple_column("col_id", "id")],
        );
        let update_outcome = service
            .apply(&table_update("sales", "orders", renamed))
            .unwrap();

        assert_eq!(service.history().len(), 3, "each confirm is one snapshot");
        assert!(table_named(service.schemas(), "sales", "invoices").is_some());
        assert!(table_named(service.schemas(), "sales", "orders").is_none());
        assert_eq!(update_outcome.changed().len(), 2);
        assert!(
            update_outcome
                .changed()
                .iter()
                .any(|entity| entity.name().as_str() == "orders")
        );
        assert!(
            update_outcome
                .changed()
                .iter()
                .any(|entity| entity.name().as_str() == "invoices")
        );

        assert!(service.undo());
        assert!(table_named(service.schemas(), "sales", "orders").is_some());
        assert!(table_named(service.schemas(), "sales", "invoices").is_none());
        assert!(service.can_redo());

        assert!(service.undo());
        assert_eq!(service.schemas(), baseline.as_slice());
        assert!(!service.can_undo());

        assert!(service.redo());
        assert!(table_named(service.schemas(), "sales", "orders").is_some());
        assert!(service.redo());
        assert!(table_named(service.schemas(), "sales", "invoices").is_some());
        assert!(!service.can_redo());
    }

    #[test]
    fn successful_delete_cascades_as_one_snapshot_and_undo_restores_dependents() {
        let schemas = vec![
            schema_with_tables(
                "sch_hr",
                "hr",
                vec![simple_table(
                    "tbl_employees",
                    "employees",
                    vec![simple_column("col_id", "id")],
                )],
            ),
            schema_with_tables(
                "sch_sales",
                "sales",
                vec![table_with_fk(
                    "tbl_orders",
                    "orders",
                    "con_fk",
                    "orders_employees_fk",
                    "hr.employees",
                )],
            ),
        ];
        let mut service = EditOperationService::new(schemas, Vec::new());
        let baseline = service.schemas().to_vec();
        let target = EntityRef::new(name("hr"), name("employees"), EntityKind::Table).unwrap();

        let outcome = service
            .apply(&EditOperation::Delete(target.clone()))
            .unwrap();

        assert_eq!(service.history().len(), 2);
        assert!(table_named(service.schemas(), "hr", "employees").is_none());
        let orders =
            table_named(service.schemas(), "sales", "orders").expect("referencing table stays");
        assert!(!constraint_names(orders).contains(&"orders_employees_fk"));
        assert!(
            outcome
                .changed()
                .iter()
                .any(|entity| entity.name().as_str() == "employees")
        );
        assert!(
            outcome
                .changed()
                .iter()
                .any(|entity| entity.name().as_str() == "orders_employees_fk")
        );

        assert!(service.undo());
        assert_eq!(service.schemas(), baseline.as_slice());
        let restored = table_named(service.schemas(), "sales", "orders").unwrap();
        assert!(constraint_names(restored).contains(&"orders_employees_fk"));
        assert!(table_named(service.schemas(), "hr", "employees").is_some());
    }

    #[test]
    fn two_commits_then_undo_then_new_commit_discards_the_redo_branch() {
        let mut service =
            EditOperationService::new(vec![empty_schema("sch_sales", "sales")], Vec::new());

        service
            .apply(&table_create(
                "sales",
                simple_table("tbl_orders", "orders", vec![simple_column("col_a", "id")]),
            ))
            .unwrap();
        service
            .apply(&table_create(
                "sales",
                simple_table(
                    "tbl_customers",
                    "customers",
                    vec![simple_column("col_b", "id")],
                ),
            ))
            .unwrap();
        assert!(service.undo());
        assert!(service.can_redo());
        assert!(table_named(service.schemas(), "sales", "customers").is_none());

        service
            .apply(&table_create(
                "sales",
                simple_table(
                    "tbl_invoices",
                    "invoices",
                    vec![simple_column("col_c", "id")],
                ),
            ))
            .unwrap();

        assert!(!service.can_redo(), "History push discards the redo branch");
        assert!(table_named(service.schemas(), "sales", "orders").is_some());
        assert!(table_named(service.schemas(), "sales", "invoices").is_some());
        assert!(table_named(service.schemas(), "sales", "customers").is_none());
        assert_eq!(service.history().len(), 3, "baseline + orders + invoices");
    }

    #[test]
    fn cancel_of_an_unconfirmed_draft_is_not_a_history_step() {
        let service =
            EditOperationService::new(vec![empty_schema("sch_sales", "sales")], Vec::new());
        let before_schemas = service.schemas().to_vec();
        let before_len = service.history().len();

        let _draft = EntityDraft::Table {
            schema: name("sales"),
            table: simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]),
        };

        assert_eq!(
            service.history().len(),
            before_len,
            "opening an editor and discarding it must not push"
        );
        assert!(!service.can_undo());
        assert_eq!(service.schemas(), before_schemas.as_slice());
        assert!(table_named(service.schemas(), "sales", "orders").is_none());
    }

    #[test]
    fn apply_is_not_called_when_validation_fails() {
        let schemas = vec![schema_with_tables(
            "sch_sales",
            "sales",
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
        )];
        let mut service = EditOperationService::new(schemas, Vec::new());
        let before = service.schemas().to_vec();

        let report = expect_invalid(service.apply(&table_create(
            "sales",
            simple_table(
                "tbl_leaked",
                "orders",
                vec![simple_column("col_leaked", "id")],
            ),
        )));

        assert!(!report.is_valid());
        assert_eq!(
            service.schemas(),
            before.as_slice(),
            "candidate must be discarded"
        );
        assert!(
            service.schemas()[0]
                .tables()
                .iter()
                .all(|table| table.id().as_str() != "tbl_leaked"),
            "a leaked candidate would have appended tbl_leaked"
        );
        assert!(!service.can_undo());
    }

    #[test]
    fn extension_delete_removes_the_extension_and_undo_restores_it() {
        let extension = simple_extension("ext_pgcrypto", "pgcrypto");
        let mut service = EditOperationService::new(
            vec![empty_schema("sch_public", "public")],
            vec![extension.clone()],
        );
        let target =
            EntityRef::new(name("public"), name("pgcrypto"), EntityKind::Extension).unwrap();

        service.apply(&EditOperation::Delete(target)).unwrap();

        assert!(service.extensions().is_empty());
        assert_eq!(service.history().len(), 2);
        assert!(service.undo());
        assert_eq!(service.extensions(), &[extension]);
    }

    fn simple_view(view_id: &str, view_name: &str, dependency: &str) -> View {
        View::new(
            id(view_id),
            name(view_name),
            vec![ViewColumn::new(name("total"), data_type("bigint"), None)],
            Definition::new("SELECT 1").unwrap(),
            vec![Reference::new(dependency, false).unwrap()],
            None,
            false,
            false,
            None,
        )
    }

    fn simple_function(function_id: &str, function_name: &str, arg_type: &str) -> Function {
        Function::new(
            id(function_id),
            name(function_name),
            vec![Argument::new(
                None,
                data_type(arg_type),
                ArgumentMode::In,
                None,
            )],
            data_type(arg_type),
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
            SourceCode::new("SELECT 1").unwrap(),
            None,
        )
    }

    fn expect_delete_noop(result: Result<CommitOutcome, CommitError>) -> CommitError {
        match result {
            Err(error @ CommitError::DeleteNoOp { .. }) => error,
            other => panic!("expected CommitError::DeleteNoOp, got {other:?}"),
        }
    }

    #[test]
    fn delete_of_a_missing_target_does_not_commit() {
        let mut service =
            EditOperationService::new(vec![empty_schema("sch_sales", "sales")], Vec::new());
        let before_len = service.history().len();

        expect_delete_noop(service.apply(&EditOperation::Delete(
            EntityRef::new(name("sales"), name("orders"), EntityKind::Table).unwrap(),
        )));

        assert_eq!(service.history().len(), before_len);
        assert!(!service.can_undo());
    }

    #[test]
    fn delete_of_an_overloaded_function_does_not_commit() {
        let schemas = vec![SchemaModel::new(
            id("sch_audit"),
            name("audit"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![
                simple_function("fn_add_int", "add", "integer"),
                simple_function("fn_add_text", "add", "text"),
            ],
            Vec::new(),
        )];
        let mut service = EditOperationService::new(schemas, Vec::new());
        let before = service.schemas().to_vec();
        let before_len = service.history().len();

        expect_delete_noop(service.apply(&EditOperation::Delete(
            EntityRef::new(name("audit"), name("add"), EntityKind::Function).unwrap(),
        )));

        assert_eq!(service.schemas(), before.as_slice());
        assert_eq!(service.history().len(), before_len);
        assert_eq!(service.schemas()[0].functions().len(), 2);
    }

    #[test]
    fn delete_of_a_missing_extension_does_not_commit() {
        let mut service =
            EditOperationService::new(vec![empty_schema("sch_public", "public")], Vec::new());
        let before_len = service.history().len();

        expect_delete_noop(service.apply(&EditOperation::Delete(
            EntityRef::new(name("public"), name("pgcrypto"), EntityKind::Extension).unwrap(),
        )));

        assert_eq!(service.history().len(), before_len);
        assert!(service.extensions().is_empty());
    }

    #[test]
    fn delete_changed_includes_transitive_view_dependents() {
        let schemas = vec![SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
            vec![
                simple_view("view_totals", "order_totals", "sales.orders"),
                simple_view("view_plus", "order_totals_plus", "sales.order_totals"),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )];
        let mut service = EditOperationService::new(schemas, Vec::new());

        let outcome = service
            .apply(&EditOperation::Delete(
                EntityRef::new(name("sales"), name("orders"), EntityKind::Table).unwrap(),
            ))
            .unwrap();

        assert!(
            outcome
                .changed()
                .iter()
                .any(|entity| entity.name().as_str() == "order_totals")
        );
        assert!(
            outcome
                .changed()
                .iter()
                .any(|entity| entity.name().as_str() == "order_totals_plus")
        );
        assert!(service.schemas()[0].views().is_empty());
    }

    #[test]
    fn nested_identifier_error_on_a_table_draft_does_not_commit() {
        let mut service =
            EditOperationService::new(vec![empty_schema("sch_sales", "sales")], Vec::new());
        let before_len = service.history().len();
        let too_long = "a".repeat(MAX_IDENTIFIER_BYTES + 1);

        let report = expect_invalid(service.apply(&table_create(
            "sales",
            simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_long", &too_long)],
            ),
        )));

        assert!(report.diagnostics().iter().any(|diagnostic| matches!(
            diagnostic.kind(),
            DiagnosticKind::IdentifierTooLong { .. }
        )));
        assert_eq!(report.diagnostics()[0].field(), Some("columns[0].name"));
        assert_eq!(service.history().len(), before_len);
        assert!(table_named(service.schemas(), "sales", "orders").is_none());
    }

    #[test]
    fn contradictory_serial_and_generated_does_not_commit() {
        let mut service =
            EditOperationService::new(vec![empty_schema("sch_sales", "sales")], Vec::new());
        let before_len = service.history().len();
        let column = Column::new(
            id("col_id"),
            name("id"),
            data_type("serial"),
            None,
            true,
            ColumnGenerationRule::GeneratedExpression("1".into()),
            None,
        );

        let report = expect_invalid(service.apply(&table_create(
            "sales",
            simple_table("tbl_orders", "orders", vec![column]),
        )));

        assert!(report.diagnostics().iter().any(|diagnostic| matches!(
            diagnostic.kind(),
            DiagnosticKind::SerialAndGenerated { .. }
        )));
        assert_eq!(service.history().len(), before_len);
    }

    #[test]
    fn schema_delete_through_apply_removes_the_schema() {
        let mut service = EditOperationService::new(
            vec![schema_with_tables(
                "sch_sales",
                "sales",
                vec![simple_table(
                    "tbl_orders",
                    "orders",
                    vec![simple_column("col_id", "id")],
                )],
            )],
            Vec::new(),
        );

        let outcome = service
            .apply(&EditOperation::Delete(EntityRef::for_schema(name("sales"))))
            .unwrap();

        assert!(service.schemas().is_empty());
        assert!(
            outcome
                .changed()
                .iter()
                .any(|entity| entity.kind() == EntityKind::Schema)
        );
        assert!(
            outcome
                .changed()
                .iter()
                .any(|entity| entity.name().as_str() == "orders")
        );
        assert!(service.undo());
        assert_eq!(service.schemas().len(), 1);
    }
}
