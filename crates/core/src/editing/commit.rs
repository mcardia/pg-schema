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
//! A Create or Update also keeps the `external` flag of every reference
//! truthful in the same commit: an `external: true` reference whose target
//! now resolves in the candidate becomes internal (see
//! [`reclassify_external_references`]).
//!
//! Every Create, Update and Delete then runs its candidate through the
//! project reader's pass 2 (identity uniqueness and reference resolution,
//! [`validate_model`], the function `load_project` applies) and is refused
//! when the reader would refuse it, so a committed state is one a saved
//! project reloads from. The gate is off while the current model already
//! fails that pass, so an edit of such a model is never locked out (see
//! [`EditOperationService::apply`]).
//!
//! [`crate::history::History`] is reused, not reimplemented. The service
//! constructs with a baseline snapshot so the first successful apply
//! pushes exactly once and undo restores the pre-edit state.

use thiserror::Error;

use crate::history::History;
use crate::model::{
    Constraint, ConstraintKind, EntityId, Extension, ObjectName, Reference, ReferenceSite,
    SchemaModel, Table, rewrite_extension_references, rewrite_materialized_view_references,
    rewrite_sequence_references, rewrite_table_references, rewrite_view_references,
};
use crate::project::{
    AssembledProjectError, ProjectReferenceIndex, model_file_labels, reference_index,
    reference_target_present, validate_model, visit_entity_ids,
};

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
    DiagnosticKind, FieldPath, ValidationReport, anchored, unanchored,
    validate_contradictory_definitions, validate_identifier, validate_name_uniqueness,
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
    /// → reclassify external references → check the candidate against the
    /// project reader's pass 2 → commit exactly one ADR-011 snapshot.
    ///
    /// A candidate the reader would refuse is returned as
    /// [`CommitError::Invalid`] with the schemas, extensions and history
    /// untouched, unless the current model already fails the same checks.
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
        let mut changed =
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
        for reclassified in reclassify_external_references(
            &mut candidate_schemas,
            &mut candidate_extensions,
            operation,
        )? {
            if !changed.contains(&reclassified) {
                changed.push(reclassified);
            }
        }
        self.refuse_what_the_reader_would_refuse(
            &candidate_schemas,
            &candidate_extensions,
            operation,
        )?;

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

    /// The commit-time reader gate: a candidate that the project reader's
    /// pass 2 (identities and references, [`validate_model`]) refuses is not
    /// committed, so a committed state is one the saved project reloads from.
    /// The gate is off while the current model already fails that pass: it
    /// exists to keep a loadable model loadable, and refusing every edit of a
    /// model that is not would lock it. The current model is checked only
    /// when the candidate fails.
    fn refuse_what_the_reader_would_refuse(
        &self,
        candidate_schemas: &[SchemaModel],
        candidate_extensions: &[Extension],
        operation: &EditOperation,
    ) -> Result<(), CommitError> {
        let Err(violation) = validate_model(candidate_schemas, candidate_extensions) else {
            return Ok(());
        };
        if validate_model(&self.schemas, &self.extensions).is_err() {
            return Ok(());
        }
        Err(CommitError::Invalid(reader_refusal(
            &violation,
            operation,
            candidate_schemas,
            candidate_extensions,
        )))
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

/// The refusal report for a candidate the reader's pass 2 refuses: the
/// failure's [`DiagnosticKind`], anchored at the field of the drafted entity
/// the failure's JSON pointer lies in, or carrying no field when it lies
/// anywhere else (another entity, an id, or a Delete).
fn reader_refusal(
    violation: &AssembledProjectError,
    operation: &EditOperation,
    schemas: &[SchemaModel],
    extensions: &[Extension],
) -> ValidationReport {
    let (kind, location) = match violation {
        AssembledProjectError::DuplicateEntityId { id, .. } => {
            (DiagnosticKind::DuplicateEntityId { id: id.clone() }, None)
        }
        AssembledProjectError::MissingForeignKeyTargetTable {
            file_path,
            json_path,
            qualified_name,
        } => (
            DiagnosticKind::MissingReferencedTable {
                qualified_name: qualified_name.clone(),
            },
            Some((file_path, json_path)),
        ),
        AssembledProjectError::MissingForeignKeyTargetColumn {
            file_path,
            json_path,
            qualified_name,
            column,
        } => (
            DiagnosticKind::MissingReferencedColumn {
                qualified_name: qualified_name.clone(),
                column: column.clone(),
            },
            Some((file_path, json_path)),
        ),
        AssembledProjectError::MissingInternalReference {
            file_path,
            json_path,
            qualified_name,
            target_kind,
        } => (
            DiagnosticKind::MissingReference {
                qualified_name: qualified_name.clone(),
                target_kind: (*target_kind).to_string(),
            },
            Some((file_path, json_path)),
        ),
        AssembledProjectError::ExternalReferenceTargetsProject {
            file_path,
            json_path,
            qualified_name,
            target_kind,
        } => (
            DiagnosticKind::ExternalReferenceResolves {
                qualified_name: qualified_name.clone(),
                target_kind: (*target_kind).to_string(),
            },
            Some((file_path, json_path)),
        ),
    };
    let field = location.and_then(|(file_path, json_path)| {
        field_inside_drafted_entity(operation, schemas, extensions, file_path, json_path)
    });
    match field {
        Some(field) => anchored(field, kind),
        None => unanchored(kind),
    }
}

/// The field path, relative to the entity the operation's draft carries, of
/// the JSON pointer `json_path` in `file_path`, when the pointer lies inside
/// that entity; otherwise `None`.
///
/// The entity is located in the candidate by its id ([`visit_entity_ids`]
/// reports the pointer of each id field, whose parent object is the entity).
/// A schema draft carries only the schema's own fields, never the entities
/// its file holds, and a Delete carries no draft, so neither anchors. (A
/// duplicate id never reaches here: its pointer is an `id` field, which no
/// editor renders, and [`reader_refusal`] gives it no location.) A pointer
/// suffix `/a/0/b` becomes the field path `a[0].b`.
fn field_inside_drafted_entity(
    operation: &EditOperation,
    schemas: &[SchemaModel],
    extensions: &[Extension],
    file_path: &str,
    json_path: &str,
) -> Option<String> {
    let draft = match operation {
        EditOperation::Create(draft) | EditOperation::Update { draft, .. } => draft,
        EditOperation::Delete(_) => return None,
    };
    if matches!(draft, EntityDraft::Schema(_)) {
        return None;
    }
    let drafted = drafted_entity_id(draft);
    let mut root = None;
    let _ = visit_entity_ids(
        schemas,
        &model_file_labels(schemas),
        extensions,
        |id, file, id_pointer| {
            if id == drafted {
                root = Some((file.to_string(), id_pointer));
                return Err(());
            }
            Ok(())
        },
    );
    let (root_file, id_pointer) = root?;
    let root_pointer = id_pointer.strip_suffix("/id")?;
    if root_file != file_path {
        return None;
    }
    let suffix = json_path.strip_prefix(root_pointer)?.strip_prefix('/')?;
    Some(pointer_to_field_path(suffix))
}

/// `a/0/b` as the field path `a[0].b`: a numeric segment indexes the field
/// before it.
fn pointer_to_field_path(pointer: &str) -> String {
    let mut path = String::new();
    for segment in pointer.split('/') {
        if segment.bytes().all(|byte| byte.is_ascii_digit()) && !segment.is_empty() {
            path.push('[');
            path.push_str(segment);
            path.push(']');
        } else {
            if !path.is_empty() {
                path.push('.');
            }
            path.push_str(segment);
        }
    }
    path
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
    let mut changed = cascade(schemas, target);
    if changed.is_empty() {
        return Err(CommitError::DeleteNoOp {
            kind: target.kind(),
            name: target.name().as_str().to_string(),
        });
    }
    if target.kind() == EntityKind::Schema {
        changed.extend(detach_hosted_extensions(extensions, target.name()));
    }
    Ok(changed)
}

/// Deleting a schema keeps an extension installed in it, recorded as
/// installed outside the model (`external`): the state the model had before
/// the schema existed, which the project reader accepts, and which keeps the
/// dependency of the surviving objects on the extension represented. The
/// extension is not a model-internal dependent of the schema, so the impact
/// analysis neither lists nor cascades it. Returns the detached extensions'
/// refs, in model order, for the commit's `changed` set.
fn detach_hosted_extensions(extensions: &mut [Extension], schema: &ObjectName) -> Vec<EntityRef> {
    let mut detached = Vec::new();
    for extension in extensions {
        let install_schema = extension.install_schema();
        if install_schema.external() || install_schema.qualified_name() != schema.as_str() {
            continue;
        }
        detached.push(
            EntityRef::new(
                schema.clone(),
                extension.name().clone(),
                EntityKind::Extension,
            )
            .expect("an extension ref is schema-scoped"),
        );
        *extension = Extension::new(
            extension.id().clone(),
            extension.name().clone(),
            extension.version().clone(),
            extension.relocatable(),
            install_schema.with_external(true),
            extension.comment().map(str::to_owned),
        );
    }
    detached
}

/// The external flag follows the model: after a Create or Update, every
/// `external: true` reference whose target now resolves in the candidate
/// becomes `external: false` in the same commit (`docs/reference/model-files.md`:
/// an `external` flag is `false` exactly when the target has its own entry in
/// the project, and the project reader refuses a reference that says
/// otherwise). Only these two operations can make a target resolve — a
/// create, a rename onto the name, a column added or renamed for an `ownedBy`
/// target — and a Delete only removes names, so Delete is not rewritten.
///
/// The flip is one-way: an internal reference is never made external, and a
/// dangling internal reference is left for the reader's rules. It resolves
/// through the reader's own lookup ([`reference_target_present`], the
/// function `load_project` applies at each site), never through the import
/// graph, whose relation namespace is wider than the reader's. The
/// references the operation's own draft carries are the user's input and are
/// left as typed: an explicit `external` tick on a present target is not
/// silently undone here.
///
/// A foreign key that flips must find every one of its referenced columns on
/// the table it now resolves to; the reader checks columns of an internal
/// foreign key only, so a flip that skipped the check would commit a state it
/// refuses. The refusal carries no field: the foreign key lies outside the
/// drafted entity.
///
/// Returns the entities whose references were rebuilt, plus the table that
/// owns each flipped foreign key (the diagram draws the new edge from it).
fn reclassify_external_references(
    schemas: &mut [SchemaModel],
    extensions: &mut [Extension],
    operation: &EditOperation,
) -> Result<Vec<EntityRef>, CommitError> {
    let drafted = match operation {
        EditOperation::Create(draft) | EditOperation::Update { draft, .. } => {
            drafted_entity_id(draft)
        }
        EditOperation::Delete(_) => return Ok(Vec::new()),
    };
    let index = reference_index(schemas);
    let mut pass = Reclassification {
        index: &index,
        drafted,
        flips: Vec::new(),
        changed: Vec::new(),
    };
    for extension in extensions.iter_mut() {
        let rebuilt =
            rewrite_extension_references(extension, &mut |site, top, owner, reference| {
                pass.resolve(site, top, owner, reference)
            });
        if let Some(rebuilt) = rebuilt {
            pass.flips.clear();
            let schema = ObjectName::new(rebuilt.install_schema().qualified_name())
                .expect("install schema is a non-blank Reference");
            pass.changed.push(
                EntityRef::new(schema, rebuilt.name().clone(), EntityKind::Extension)
                    .expect("extension is not table-scoped"),
            );
            *extension = rebuilt;
        }
    }
    for schema in schemas.iter_mut() {
        if let Some(rebuilt) = pass.rewrite_schema(schema)? {
            *schema = rebuilt;
        }
    }
    Ok(pass.changed)
}

/// The state of one [`reclassify_external_references`] pass.
struct Reclassification<'a> {
    index: &'a ProjectReferenceIndex,
    /// The id of the entity the operation's draft carries.
    drafted: &'a EntityId,
    /// The references flipped by the rebuild in progress: each flipped
    /// reference's site and owning entity id, drained once the entity
    /// rebuilt has been reported.
    flips: Vec<(ReferenceSite, EntityId)>,
    changed: Vec<EntityRef>,
}

impl Reclassification<'_> {
    /// The resolver of the shared entity rebuild (`crate::model`'s
    /// `reference_rewrite`): `external` stays as it is unless the reference
    /// is external, is not the draft's own, and its target is present.
    fn resolve(
        &mut self,
        site: ReferenceSite,
        top: &EntityId,
        owner: &EntityId,
        reference: &Reference,
    ) -> bool {
        if !reference.external() {
            return false;
        }
        if top == self.drafted || owner == self.drafted {
            return true;
        }
        if reference_target_present(self.index, site, reference) {
            self.flips.push((site, owner.clone()));
            return false;
        }
        true
    }

    /// `schema` with every flipped reference of its sequences, tables, views
    /// and materialized views rebuilt, or `None` when nothing flipped.
    fn rewrite_schema(&mut self, schema: &SchemaModel) -> Result<Option<SchemaModel>, CommitError> {
        let schema_name = schema.name();
        let mut any = false;

        let mut sequences = Vec::with_capacity(schema.sequences().len());
        for sequence in schema.sequences() {
            let rebuilt =
                rewrite_sequence_references(sequence, &mut |site, top, owner, reference| {
                    self.resolve(site, top, owner, reference)
                });
            if rebuilt.is_some() {
                self.flips.clear();
                self.changed.push(
                    EntityRef::new(
                        schema_name.clone(),
                        sequence.name().clone(),
                        EntityKind::Sequence,
                    )
                    .expect("sequence is schema-scoped"),
                );
            }
            any |= rebuilt.is_some();
            sequences.push(rebuilt.unwrap_or_else(|| sequence.clone()));
        }

        let mut tables = Vec::with_capacity(schema.tables().len());
        for table in schema.tables() {
            let rebuilt = rewrite_table_references(table, &mut |site, top, owner, reference| {
                self.resolve(site, top, owner, reference)
            });
            if let Some(rebuilt) = &rebuilt {
                self.report_table(schema_name, rebuilt)?;
            }
            any |= rebuilt.is_some();
            tables.push(rebuilt.unwrap_or_else(|| table.clone()));
        }

        let mut views = Vec::with_capacity(schema.views().len());
        for view in schema.views() {
            let rebuilt = rewrite_view_references(view, &mut |site, top, owner, reference| {
                self.resolve(site, top, owner, reference)
            });
            if rebuilt.is_some() {
                self.flips.clear();
                self.changed.push(
                    EntityRef::new(schema_name.clone(), view.name().clone(), EntityKind::View)
                        .expect("view is schema-scoped"),
                );
            }
            any |= rebuilt.is_some();
            views.push(rebuilt.unwrap_or_else(|| view.clone()));
        }

        let mut materialized_views = Vec::with_capacity(schema.materialized_views().len());
        for materialized_view in schema.materialized_views() {
            let rebuilt = rewrite_materialized_view_references(
                materialized_view,
                &mut |site, top, owner, reference| self.resolve(site, top, owner, reference),
            );
            if rebuilt.is_some() {
                self.flips.clear();
                self.changed.push(
                    EntityRef::new(
                        schema_name.clone(),
                        materialized_view.name().clone(),
                        EntityKind::MaterializedView,
                    )
                    .expect("materialized view is schema-scoped"),
                );
            }
            any |= rebuilt.is_some();
            materialized_views.push(rebuilt.unwrap_or_else(|| materialized_view.clone()));
        }

        if !any {
            return Ok(None);
        }
        Ok(Some(SchemaModel::new(
            schema.id().clone(),
            schema_name.clone(),
            schema.comment().map(str::to_string),
            sequences,
            schema.enum_types().to_vec(),
            schema.domain_types().to_vec(),
            schema.composite_types().to_vec(),
            tables,
            views,
            materialized_views,
            schema.functions().to_vec(),
            schema.procedures().to_vec(),
        )))
    }

    /// Reports what flipped inside the rebuilt `table`: each flipped foreign
    /// key (checked against its target's columns) and the table that owns
    /// it, each flipped trigger, and a partition whose parent flipped.
    fn report_table(&mut self, schema: &ObjectName, table: &Table) -> Result<(), CommitError> {
        let flips = std::mem::take(&mut self.flips);
        for (site, owner) in flips {
            match site {
                ReferenceSite::ForeignKeyTable => {
                    let constraint = table
                        .constraints()
                        .iter()
                        .find(|constraint| constraint.id() == &owner)
                        .expect("a flipped foreign key is in the rebuilt table");
                    self.check_referenced_columns(constraint)?;
                    self.changed.push(
                        EntityRef::with_parent_table(
                            schema.clone(),
                            table.name().clone(),
                            constraint.name().clone(),
                            EntityKind::Constraint,
                        )
                        .expect("constraint is table-scoped"),
                    );
                    self.changed.push(table_ref(schema, table));
                }
                ReferenceSite::TriggerFunction | ReferenceSite::ConstraintTable => {
                    let trigger = table
                        .triggers()
                        .iter()
                        .find(|trigger| trigger.id() == &owner)
                        .expect("a flipped trigger is in the rebuilt table");
                    let reported = EntityRef::with_parent_table(
                        schema.clone(),
                        table.name().clone(),
                        trigger.name().clone(),
                        EntityKind::Trigger,
                    )
                    .expect("trigger is table-scoped");
                    if !self.changed.contains(&reported) {
                        self.changed.push(reported);
                    }
                }
                ReferenceSite::PartitionParent => self.changed.push(table_ref(schema, table)),
                // Sites a table never owns: the rebuild of a table cannot
                // flip them.
                ReferenceSite::InstallSchema
                | ReferenceSite::OwnedBy
                | ReferenceSite::ViewDependency
                | ReferenceSite::MaterializedViewDependency => {}
            }
        }
        Ok(())
    }

    /// A foreign key that flips to internal needs each referenced column on
    /// the table it resolves to (the reader checks them for an internal
    /// foreign key only).
    fn check_referenced_columns(&self, constraint: &Constraint) -> Result<(), CommitError> {
        let ConstraintKind::ForeignKey {
            referenced_table,
            referenced_columns,
            ..
        } = constraint.kind()
        else {
            return Ok(());
        };
        let target_columns = self.index.table_columns(referenced_table.qualified_name());
        for column in referenced_columns {
            if !target_columns.is_some_and(|columns| columns.contains(column)) {
                return Err(CommitError::Invalid(unanchored(
                    DiagnosticKind::MissingReferencedColumn {
                        qualified_name: referenced_table.qualified_name().to_string(),
                        column: column.clone(),
                    },
                )));
            }
        }
        Ok(())
    }
}

fn table_ref(schema: &ObjectName, table: &Table) -> EntityRef {
    EntityRef::new(schema.clone(), table.name().clone(), EntityKind::Table)
        .expect("table is schema-scoped")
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

/// The id of the entity a draft carries: the top-level entity the
/// operation creates or replaces. The references it holds (and, for a table
/// or partition draft, those of its constraints and triggers, which travel
/// with it) are the draft's own, exempt from reclassification.
fn drafted_entity_id(draft: &EntityDraft) -> &EntityId {
    match draft {
        EntityDraft::Schema(schema) => schema.id(),
        EntityDraft::Table { table, .. }
        | EntityDraft::Partition {
            partition: table, ..
        } => table.id(),
        EntityDraft::Column { column, .. } => column.id(),
        EntityDraft::Constraint { constraint, .. } => constraint.id(),
        EntityDraft::Index { index, .. } => index.id(),
        EntityDraft::View { view, .. } => view.id(),
        EntityDraft::MaterializedView {
            materialized_view, ..
        } => materialized_view.id(),
        EntityDraft::Function { function, .. } => function.id(),
        EntityDraft::Procedure { procedure, .. } => procedure.id(),
        EntityDraft::Trigger { trigger, .. } => trigger.id(),
        EntityDraft::Sequence { sequence, .. } => sequence.id(),
        EntityDraft::Enum { enum_type, .. } => enum_type.id(),
        EntityDraft::Domain { domain_type, .. } => domain_type.id(),
        EntityDraft::Composite { composite_type, .. } => composite_type.id(),
        EntityDraft::Extension(extension) => extension.id(),
        EntityDraft::RlsPolicy { policy, .. } => policy.id(),
    }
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
        Argument, ArgumentMode, Column, ColumnGenerationRule, CompositeAttribute, CompositeType,
        Constraint, ConstraintKind, ConstraintTriggerDetails, DataType, Deferrability, Definition,
        DeleteAction, DomainType, EntityId, EnumType, ExtensionVersion, Function, Language,
        MatchType, MaterializedView, ObjectName, ParallelSafety, PartitionMembership, Procedure,
        Reference, ReferentialAction, RoutineSecurity, RowSecurity, Sequence, SourceCode, Table,
        Trigger, TriggerEvent, TriggerLevel, TriggerTiming, View, ViewColumn, Volatility,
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

    fn hosted_extension(
        extension_id: &str,
        extension_name: &str,
        host: &str,
        external: bool,
    ) -> Extension {
        Extension::new(
            id(extension_id),
            name(extension_name),
            ExtensionVersion::new("1.0").unwrap(),
            true,
            Reference::new(host, external).unwrap(),
            None,
        )
    }

    fn write_files(
        schemas: &[SchemaModel],
        extensions: &[Extension],
    ) -> crate::project::ProjectFileSet {
        let layout = crate::layout::LayoutSnapshot::new();
        crate::project::write_project(&crate::project::ProjectWriteInput::new(
            schemas, extensions, &layout,
        ))
        .expect("write_project accepts the model")
    }

    /// Read a written file set back through the project reader.
    fn load_files(file_set: &crate::project::ProjectFileSet) -> Result<(), String> {
        let manifest: serde_json::Value =
            serde_json::from_str(file_set.manifest()).map_err(|error| error.to_string())?;
        let layout: serde_json::Value =
            serde_json::from_str(file_set.layout()).map_err(|error| error.to_string())?;
        let mut schema_files = std::collections::HashMap::new();
        for file in file_set.schemas() {
            let value: serde_json::Value =
                serde_json::from_str(file.contents()).map_err(|error| error.to_string())?;
            schema_files.insert(file.path().to_string(), value);
        }
        crate::project::load_project(manifest, &schema_files, layout)
            .map(|_| ())
            .map_err(|error| format!("load_project refused the saved model: {error}"))
    }

    fn manifest_extensions(file_set: &crate::project::ProjectFileSet) -> serde_json::Value {
        let manifest: serde_json::Value = serde_json::from_str(file_set.manifest()).unwrap();
        manifest["extensions"].clone()
    }

    #[test]
    fn delete_of_a_schema_hosting_an_extension_detaches_it_to_external() {
        let schemas = vec![
            schema_with_tables(
                "sch_public",
                "public",
                vec![simple_table(
                    "tbl_t",
                    "t",
                    vec![simple_column("col_id", "id")],
                )],
            ),
            empty_schema("sch_util", "util"),
        ];
        let hosted = hosted_extension("ext_citext", "citext", "public", false);
        let elsewhere = hosted_extension("ext_pgcrypto", "pgcrypto", "util", false);
        let already_external = hosted_extension("ext_btree_gist", "btree_gist", "public", true);
        let extensions = vec![hosted.clone(), elsewhere.clone(), already_external.clone()];
        let mut service = EditOperationService::new(schemas, extensions.clone());
        let before = write_files(service.schemas(), service.extensions());

        let outcome = service
            .apply(&EditOperation::Delete(EntityRef::for_schema(name(
                "public",
            ))))
            .unwrap();

        let detached = hosted_extension("ext_citext", "citext", "public", true);
        assert_eq!(
            service.extensions(),
            &[detached.clone(), elsewhere, already_external]
        );
        assert!(outcome.changed().contains(
            &EntityRef::new(name("public"), name("citext"), EntityKind::Extension).unwrap()
        ));
        assert_eq!(
            outcome
                .changed()
                .iter()
                .filter(|entity| entity.kind() == EntityKind::Extension)
                .count(),
            1
        );
        let after = write_files(service.schemas(), service.extensions());
        load_files(&after).unwrap();

        assert!(service.undo());
        assert_eq!(service.extensions(), &extensions[..]);
        assert_eq!(write_files(service.schemas(), service.extensions()), before);
        assert!(service.redo());
        assert_eq!(service.extensions()[0], detached);
        assert_eq!(write_files(service.schemas(), service.extensions()), after);
    }

    #[test]
    fn delete_of_a_schema_without_a_hosted_extension_leaves_extensions_alone() {
        let extension = hosted_extension("ext_pgcrypto", "pgcrypto", "util", false);
        let mut service = EditOperationService::new(
            vec![
                empty_schema("sch_public", "public"),
                empty_schema("sch_util", "util"),
            ],
            vec![extension.clone()],
        );

        let outcome = service
            .apply(&EditOperation::Delete(EntityRef::for_schema(name(
                "public",
            ))))
            .unwrap();

        assert_eq!(service.extensions(), &[extension]);
        assert!(
            outcome
                .changed()
                .iter()
                .all(|entity| entity.kind() != EntityKind::Extension)
        );
    }

    #[test]
    fn delete_of_a_table_named_like_a_host_schema_leaves_extensions_alone() {
        let extension = hosted_extension("ext_citext", "citext", "util", false);
        let mut service = EditOperationService::new(
            vec![
                schema_with_tables(
                    "sch_public",
                    "public",
                    vec![simple_table(
                        "tbl_util",
                        "util",
                        vec![simple_column("col_id", "id")],
                    )],
                ),
                empty_schema("sch_util", "util"),
            ],
            vec![extension.clone()],
        );
        let target = EntityRef::new(name("public"), name("util"), EntityKind::Table).unwrap();

        let outcome = service.apply(&EditOperation::Delete(target)).unwrap();

        assert_eq!(service.extensions(), &[extension]);
        assert!(
            outcome
                .changed()
                .iter()
                .all(|entity| entity.kind() != EntityKind::Extension)
        );
    }

    #[test]
    fn delete_of_a_missing_schema_does_not_touch_extensions() {
        let extension = hosted_extension("ext_citext", "citext", "public", false);
        let mut service = EditOperationService::new(
            vec![empty_schema("sch_util", "util")],
            vec![extension.clone()],
        );

        let error = expect_delete_noop(service.apply(&EditOperation::Delete(
            EntityRef::for_schema(name("public")),
        )));

        assert!(matches!(error, CommitError::DeleteNoOp { .. }));
        assert_eq!(service.extensions(), &[extension]);
        assert_eq!(service.history().len(), 1);
    }

    const HOST_POOL: [&str; 4] = ["public", "util", "a.b", "Mixed"];

    /// Where one generated extension is installed: in a modeled schema
    /// (internal), under the name of a modeled schema with the external
    /// flag set, or under a name no modeled schema carries (external).
    #[derive(Debug, Clone, Copy)]
    enum Host {
        Internal(usize),
        ExternalNamed(usize),
        ExternalAbsent,
    }

    fn host_options() -> Vec<Host> {
        let mut hosts: Vec<Host> = (0..HOST_POOL.len()).map(Host::Internal).collect();
        hosts.extend((0..HOST_POOL.len()).map(Host::ExternalNamed));
        hosts.push(Host::ExternalAbsent);
        hosts
    }

    fn generated_extension(index: usize, host: Host) -> Extension {
        const NAMES: [&str; 3] = ["citext", "pgcrypto", "btree_gist"];
        let (host_name, external) = match host {
            Host::Internal(pool) => (HOST_POOL[pool], false),
            Host::ExternalNamed(pool) => (HOST_POOL[pool], true),
            Host::ExternalAbsent => ("absent", true),
        };
        hosted_extension(&format!("ext_{index}"), NAMES[index], host_name, external)
    }

    fn pool_schemas() -> Vec<SchemaModel> {
        HOST_POOL
            .iter()
            .enumerate()
            .map(|(index, schema_name)| {
                schema_with_tables(
                    &format!("sch_{index}"),
                    schema_name,
                    vec![simple_table(
                        &format!("tbl_{index}"),
                        "t",
                        vec![simple_column(&format!("col_{index}"), "id")],
                    )],
                )
            })
            .collect()
    }

    /// The independent oracle: the saved manifest's `extensions` array
    /// before the delete, with each internal extension whose
    /// `installSchema` names the deleted schema flipped to external.
    fn expected_extensions(before: &serde_json::Value, deleted: &str) -> serde_json::Value {
        let mut expected = before.clone();
        for extension in expected.as_array_mut().unwrap() {
            let install = &mut extension["installSchema"];
            if install["external"] == false && install["qualifiedName"] == deleted {
                install["external"] = serde_json::Value::Bool(true);
            }
        }
        expected
    }

    /// The reader's rule, restated from the saved manifest alone: an
    /// internal install schema must be a saved schema, and an external
    /// one must not be.
    fn reader_accepts(
        extensions: &serde_json::Value,
        schema_names: &std::collections::HashSet<&str>,
    ) -> bool {
        extensions.as_array().unwrap().iter().all(|extension| {
            let install = &extension["installSchema"];
            let present = schema_names.contains(install["qualifiedName"].as_str().unwrap());
            present == (install["external"] == false)
        })
    }

    #[test]
    fn deleting_each_schema_detaches_exactly_the_hosted_extensions_over_the_driven_range() {
        let hosts = host_options();
        let mut cases = 0usize;
        let mut loaded = 0usize;
        let mut detached_cases = 0usize;
        for first in &hosts {
            for second in &hosts {
                for third in &hosts {
                    let extensions: Vec<Extension> = [first, second, third]
                        .iter()
                        .enumerate()
                        .map(|(index, host)| generated_extension(index, **host))
                        .collect();
                    let schemas = pool_schemas();
                    let before = write_files(&schemas, &extensions);
                    let before_extensions = manifest_extensions(&before);
                    for target_name in HOST_POOL.iter().chain(std::iter::once(&"missing")) {
                        cases += 1;
                        let mut service =
                            EditOperationService::new(schemas.clone(), extensions.clone());
                        let result = service.apply(&EditOperation::Delete(EntityRef::for_schema(
                            name(target_name),
                        )));
                        let context = format!("{extensions:?} delete {target_name}");
                        if *target_name == "missing" {
                            assert!(
                                matches!(result, Err(CommitError::DeleteNoOp { .. })),
                                "{context}"
                            );
                            assert_eq!(service.extensions(), &extensions[..], "{context}");
                            continue;
                        }
                        let outcome = result.unwrap_or_else(|error| panic!("{context}: {error}"));
                        let after = write_files(service.schemas(), service.extensions());
                        let expected = expected_extensions(&before_extensions, target_name);
                        assert_eq!(manifest_extensions(&after), expected, "{context}");
                        let hosted_count = before_extensions
                            .as_array()
                            .unwrap()
                            .iter()
                            .filter(|extension| {
                                extension["installSchema"]["external"] == false
                                    && extension["installSchema"]["qualifiedName"] == *target_name
                            })
                            .count();
                        let reported = outcome
                            .changed()
                            .iter()
                            .filter(|entity| entity.kind() == EntityKind::Extension)
                            .count();
                        assert_eq!(reported, hosted_count, "{context}");
                        detached_cases += usize::from(hosted_count > 0);
                        let remaining: std::collections::HashSet<&str> = HOST_POOL
                            .iter()
                            .copied()
                            .filter(|schema_name| schema_name != target_name)
                            .collect();
                        let verdict = load_files(&after);
                        assert_eq!(
                            verdict.is_ok(),
                            reader_accepts(&expected, &remaining),
                            "{context}: {verdict:?}"
                        );
                        loaded += usize::from(verdict.is_ok());
                        assert!(service.undo(), "{context}");
                        assert_eq!(
                            write_files(service.schemas(), service.extensions()),
                            before,
                            "{context}"
                        );
                        assert!(service.redo(), "{context}");
                        assert_eq!(
                            write_files(service.schemas(), service.extensions()),
                            after,
                            "{context}"
                        );
                    }
                }
            }
        }
        assert_eq!(cases, 9 * 9 * 9 * 5);
        assert!(cases >= 976, "{cases} cases");
        assert!(detached_cases >= 800, "{detached_cases} detaching cases");
        assert!(loaded >= 800, "{loaded} loadable cases");
    }

    // ---- External-flag reclassification (plan step 20, option (C)) ----

    fn schema_with_parts(
        schema_id: &str,
        schema_name: &str,
        sequences: Vec<Sequence>,
        tables: Vec<Table>,
        views: Vec<View>,
        materialized_views: Vec<MaterializedView>,
    ) -> SchemaModel {
        SchemaModel::new(
            id(schema_id),
            name(schema_name),
            None,
            sequences,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            tables,
            views,
            materialized_views,
            Vec::new(),
            Vec::new(),
        )
    }

    fn external_fk_table(
        table_id: &str,
        table_name: &str,
        constraint_id: &str,
        constraint_name: &str,
        referenced: &str,
        referenced_columns: &[&str],
    ) -> Table {
        let fk = Constraint::new(
            id(constraint_id),
            name(constraint_name),
            ConstraintKind::ForeignKey {
                columns: vec!["id".into()],
                referenced_table: Reference::new(referenced, true).unwrap(),
                referenced_columns: referenced_columns.iter().map(|c| (*c).into()).collect(),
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
            vec![simple_column(&format!("{table_id}_id"), "id")],
            vec![fk],
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn owned_sequence(sequence_id: &str, sequence_name: &str, owned_by: &str) -> Sequence {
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
            Some(Reference::new(owned_by, true).unwrap()),
            None,
        )
    }

    fn external_view(view_id: &str, view_name: &str, dependency: &str) -> View {
        View::new(
            id(view_id),
            name(view_name),
            vec![ViewColumn::new(name("total"), data_type("bigint"), None)],
            Definition::new("SELECT 1").unwrap(),
            vec![Reference::new(dependency, true).unwrap()],
            None,
            false,
            false,
            None,
        )
    }

    fn external_materialized_view(
        view_id: &str,
        view_name: &str,
        dependency: &str,
    ) -> MaterializedView {
        MaterializedView::new(
            id(view_id),
            name(view_name),
            vec![ViewColumn::new(name("total"), data_type("bigint"), None)],
            Definition::new("SELECT 1").unwrap(),
            vec![Reference::new(dependency, true).unwrap()],
            true,
            Vec::new(),
            None,
        )
    }

    fn table_with_trigger(
        table_id: &str,
        table_name: &str,
        function: &str,
        constraint_table: Option<&str>,
    ) -> Table {
        let trigger = Trigger::new(
            id(&format!("{table_id}_trg")),
            name("audit_trg"),
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            Reference::new(function, true).unwrap(),
            Vec::new(),
            None,
            None,
            None,
            None,
            true,
            constraint_table.map(|target| {
                ConstraintTriggerDetails::new(
                    Deferrability::Deferrable {
                        initially_deferred: true,
                    },
                    Some(Reference::new(target, true).unwrap()),
                )
            }),
            None,
        );
        Table::new(
            id(table_id),
            name(table_name),
            None,
            false,
            vec![simple_column(&format!("{table_id}_id"), "id")],
            Vec::new(),
            Vec::new(),
            vec![trigger],
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        )
    }

    fn partition_table(table_id: &str, table_name: &str, parent: &str) -> Table {
        Table::new(
            id(table_id),
            name(table_name),
            None,
            false,
            vec![simple_column(&format!("{table_id}_id"), "id")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            Some(PartitionMembership::new(
                Reference::new(parent, true).unwrap(),
                "FOR VALUES IN (1)",
                false,
            )),
        )
    }

    fn schema_named_in<'a>(schemas: &'a [SchemaModel], schema: &str) -> &'a SchemaModel {
        schemas
            .iter()
            .find(|candidate| candidate.name().as_str() == schema)
            .unwrap()
    }

    fn function_create(schema: &str, function_id: &str, function_name: &str) -> EditOperation {
        EditOperation::Create(EntityDraft::Function {
            schema: name(schema),
            function: simple_function(function_id, function_name, "integer"),
        })
    }

    fn view_create(schema: &str, view: View) -> EditOperation {
        EditOperation::Create(EntityDraft::View {
            schema: name(schema),
            view,
        })
    }

    fn table_ref(schema: &str, table: &str) -> EntityRef {
        EntityRef::new(name(schema), name(table), EntityKind::Table).unwrap()
    }

    fn scoped_ref(schema: &str, table: &str, entity: &str, kind: EntityKind) -> EntityRef {
        EntityRef::with_parent_table(name(schema), name(table), name(entity), kind).unwrap()
    }

    /// Commit `operation` over a model whose reference is external, and
    /// check the contract every reclassification shares: the flag read by
    /// `flag` flips to internal in the same commit, the written result loads
    /// through the project reader, every `expected` referrer is in
    /// `changed`, and undo restores the written files exactly.
    fn assert_reclassified(
        schemas: Vec<SchemaModel>,
        extensions: Vec<Extension>,
        operation: EditOperation,
        flag: impl Fn(&EditOperationService) -> bool,
        expected: &[EntityRef],
    ) {
        let mut service = EditOperationService::new(schemas, extensions);
        load_files(&write_files(service.schemas(), service.extensions()))
            .expect("the starting model loads");
        let before = write_files(service.schemas(), service.extensions());
        assert!(flag(&service), "the reference starts external");

        let outcome = service
            .apply(&operation)
            .unwrap_or_else(|error| panic!("{error:?}"));

        assert!(
            !flag(&service),
            "the reference is internal after the commit"
        );
        let after = write_files(service.schemas(), service.extensions());
        load_files(&after).expect("the committed model loads");
        for referrer in expected {
            assert!(
                outcome.changed().contains(referrer),
                "{referrer:?} missing from {:?}",
                outcome.changed()
            );
        }
        assert!(service.undo());
        assert!(flag(&service), "undo restores the external flag");
        assert_eq!(write_files(service.schemas(), service.extensions()), before);
        assert!(service.redo());
        assert_eq!(write_files(service.schemas(), service.extensions()), after);
    }

    #[test]
    fn e1_creating_the_install_schema_of_an_external_extension_reclassifies_it() {
        assert_reclassified(
            vec![empty_schema("sch_util", "util")],
            vec![hosted_extension("ext_citext", "citext", "public", true)],
            schema_create("sch_public", "public"),
            |service| service.extensions()[0].install_schema().external(),
            &[EntityRef::new(name("public"), name("citext"), EntityKind::Extension).unwrap()],
        );
    }

    #[test]
    fn e2_creating_the_target_table_of_an_external_foreign_key_reclassifies_it() {
        let flag = |service: &EditOperationService| {
            let ConstraintKind::ForeignKey {
                referenced_table, ..
            } = table_named(service.schemas(), "sales", "orders")
                .unwrap()
                .constraints()[0]
                .kind()
            else {
                unreachable!()
            };
            referenced_table.external()
        };
        let employees = simple_table(
            "tbl_employees",
            "employees",
            vec![simple_column("col_emp_id", "id")],
        );
        assert_reclassified(
            vec![
                schema_with_tables(
                    "sch_sales",
                    "sales",
                    vec![external_fk_table(
                        "tbl_orders",
                        "orders",
                        "con_orders_fk",
                        "orders_fk",
                        "hr.employees",
                        &["id"],
                    )],
                ),
                empty_schema("sch_hr", "hr"),
            ],
            Vec::new(),
            table_create("hr", employees),
            flag,
            &[
                scoped_ref("sales", "orders", "orders_fk", EntityKind::Constraint),
                table_ref("sales", "orders"),
            ],
        );
    }

    #[test]
    fn creating_the_schema_of_an_external_foreign_key_target_keeps_it_external() {
        let mut service = EditOperationService::new(
            vec![schema_with_tables(
                "sch_sales",
                "sales",
                vec![external_fk_table(
                    "tbl_orders",
                    "orders",
                    "con_orders_fk",
                    "orders_fk",
                    "hr.employees",
                    &["id"],
                )],
            )],
            Vec::new(),
        );
        let before = service.schemas().to_vec();

        let outcome = service.apply(&schema_create("sch_hr", "hr")).unwrap();

        assert_eq!(&service.schemas()[..1], &before[..]);
        assert_eq!(outcome.changed().len(), 1, "{:?}", outcome.changed());
        load_files(&write_files(service.schemas(), service.extensions())).unwrap();
    }

    #[test]
    fn creating_the_target_table_without_a_referenced_column_is_refused_and_names_it() {
        let mut service = EditOperationService::new(
            vec![
                schema_with_tables(
                    "sch_sales",
                    "sales",
                    vec![external_fk_table(
                        "tbl_orders",
                        "orders",
                        "con_orders_fk",
                        "orders_fk",
                        "hr.employees",
                        &["id", "badge"],
                    )],
                ),
                empty_schema("sch_hr", "hr"),
            ],
            Vec::new(),
        );
        let schemas_before = service.schemas().to_vec();
        let history_before = service.history().len();

        let report = expect_invalid(service.apply(&table_create(
            "hr",
            simple_table(
                "tbl_employees",
                "employees",
                vec![simple_column("col_emp_id", "id")],
            ),
        )));

        assert_eq!(report.diagnostics().len(), 1, "{report:?}");
        let diagnostic = &report.diagnostics()[0];
        assert_eq!(diagnostic.field(), None);
        assert_eq!(
            diagnostic.kind(),
            &DiagnosticKind::MissingReferencedColumn {
                qualified_name: "hr.employees".into(),
                column: "badge".into(),
            }
        );
        assert_eq!(service.schemas(), &schemas_before[..]);
        assert_eq!(service.history().len(), history_before);
    }

    #[test]
    fn d11_renaming_a_schema_onto_the_target_of_an_external_foreign_key_reclassifies_it() {
        let flag = |service: &EditOperationService| {
            let ConstraintKind::ForeignKey {
                referenced_table, ..
            } = table_named(service.schemas(), "sales", "orders")
                .unwrap()
                .constraints()[0]
                .kind()
            else {
                unreachable!()
            };
            referenced_table.external()
        };
        assert_reclassified(
            vec![
                schema_with_tables(
                    "sch_sales",
                    "sales",
                    vec![external_fk_table(
                        "tbl_orders",
                        "orders",
                        "con_orders_fk",
                        "orders_fk",
                        "legacy.customers",
                        &["id"],
                    )],
                ),
                schema_with_tables(
                    "sch_crm",
                    "crm",
                    vec![simple_table(
                        "tbl_customers",
                        "customers",
                        vec![simple_column("col_cust_id", "id")],
                    )],
                ),
            ],
            Vec::new(),
            EditOperation::Update {
                target: EntityRef::for_schema(name("crm")),
                draft: EntityDraft::Schema(SchemaDraft::new(id("sch_crm"), name("legacy"), None)),
            },
            flag,
            &[
                scoped_ref("sales", "orders", "orders_fk", EntityKind::Constraint),
                table_ref("sales", "orders"),
            ],
        );
    }

    fn owned_by_flag(service: &EditOperationService) -> bool {
        schema_named_in(service.schemas(), "sales").sequences()[0]
            .owned_by()
            .unwrap()
            .external()
    }

    fn sequence_world(table_columns: Vec<Column>) -> Vec<SchemaModel> {
        vec![schema_with_parts(
            "sch_sales",
            "sales",
            vec![owned_sequence("seq_s", "s", "sales.t.c")],
            vec![simple_table("tbl_t", "t", table_columns)],
            Vec::new(),
            Vec::new(),
        )]
    }

    #[test]
    fn e3_adding_the_owning_column_through_a_column_create_reclassifies_the_sequence() {
        assert_reclassified(
            sequence_world(vec![simple_column("col_id", "id")]),
            Vec::new(),
            EditOperation::Create(EntityDraft::Column {
                schema: name("sales"),
                table: name("t"),
                column: simple_column("col_c", "c"),
            }),
            owned_by_flag,
            &[EntityRef::new(name("sales"), name("s"), EntityKind::Sequence).unwrap()],
        );
    }

    #[test]
    fn e3_adding_the_owning_column_through_a_table_update_reclassifies_the_sequence() {
        assert_reclassified(
            sequence_world(vec![simple_column("col_id", "id")]),
            Vec::new(),
            table_update(
                "sales",
                "t",
                simple_table(
                    "tbl_t",
                    "t",
                    vec![simple_column("col_id", "id"), simple_column("col_c", "c")],
                ),
            ),
            owned_by_flag,
            &[EntityRef::new(name("sales"), name("s"), EntityKind::Sequence).unwrap()],
        );
    }

    #[test]
    fn route_a_an_external_flag_the_draft_itself_carries_is_not_flipped_and_the_gate_refuses_it() {
        let mut service = EditOperationService::new(
            vec![empty_schema("sch_public", "public")],
            vec![hosted_extension("ext_citext", "citext", "public", false)],
        );
        let ticked = hosted_extension("ext_citext", "citext", "public", true);

        // Flipped, the ticked flag would commit; it is refused because the
        // reclassification leaves the draft's own reference as typed and the
        // reader's pass 2 then refuses the candidate.
        let report = refused_and_untouched(
            &mut service,
            &EditOperation::Update {
                target: EntityRef::new(name("public"), name("citext"), EntityKind::Extension)
                    .unwrap(),
                draft: EntityDraft::Extension(ticked),
            },
        );

        assert_eq!(
            errors_of(&report),
            vec![(
                Some("installSchema"),
                &DiagnosticKind::ExternalReferenceResolves {
                    qualified_name: "public".into(),
                    target_kind: "schema".into(),
                }
            )]
        );
    }

    #[test]
    fn the_flip_is_one_way_and_a_dangling_internal_reference_stays_internal() {
        let mut service = EditOperationService::new(
            vec![schema_with_parts(
                "sch_sales",
                "sales",
                Vec::new(),
                Vec::new(),
                vec![simple_view("vw_v", "v", "sales.gone")],
                Vec::new(),
            )],
            Vec::new(),
        );

        service.apply(&schema_create("sch_hr", "hr")).unwrap();

        let dependency = &schema_named_in(service.schemas(), "sales").views()[0].dependencies()[0];
        assert!(!dependency.external());
        assert_eq!(dependency.qualified_name(), "sales.gone");
    }

    #[test]
    fn a_constraint_the_draft_carries_is_not_flipped_and_the_gate_refuses_it_at_the_field() {
        let mut service = EditOperationService::new(
            vec![
                schema_with_tables(
                    "sch_hr",
                    "hr",
                    vec![simple_table(
                        "tbl_employees",
                        "employees",
                        vec![simple_column("col_emp_id", "id")],
                    )],
                ),
                schema_with_tables(
                    "sch_sales",
                    "sales",
                    vec![simple_table(
                        "tbl_orders",
                        "orders",
                        vec![simple_column("col_ord_id", "id")],
                    )],
                ),
            ],
            Vec::new(),
        );
        let constraint = external_fk_table(
            "tbl_scratch",
            "scratch",
            "con_orders_fk",
            "orders_fk",
            "hr.employees",
            &["id"],
        )
        .constraints()[0]
            .clone();

        let report = refused_and_untouched(
            &mut service,
            &EditOperation::Create(EntityDraft::Constraint {
                schema: name("sales"),
                table: name("orders"),
                constraint,
            }),
        );

        assert_eq!(
            errors_of(&report),
            vec![(
                Some("referencedTable"),
                &DiagnosticKind::ExternalReferenceResolves {
                    qualified_name: "hr.employees".into(),
                    target_kind: "table".into(),
                }
            )]
        );
    }

    #[test]
    fn a_nested_constraint_the_table_draft_carries_is_not_flipped_and_the_gate_refuses_it_at_the_field()
     {
        let mut service = EditOperationService::new(
            vec![
                schema_with_tables(
                    "sch_hr",
                    "hr",
                    vec![simple_table(
                        "tbl_employees",
                        "employees",
                        vec![simple_column("col_emp_id", "id")],
                    )],
                ),
                empty_schema("sch_sales", "sales"),
            ],
            Vec::new(),
        );
        let orders = external_fk_table(
            "tbl_orders",
            "orders",
            "con_orders_fk",
            "orders_fk",
            "hr.employees",
            &["id"],
        );
        assert_ne!(orders.id(), orders.constraints()[0].id());

        let report = refused_and_untouched(&mut service, &table_create("sales", orders));

        assert_eq!(
            errors_of(&report),
            vec![(
                Some("constraints[0].referencedTable"),
                &DiagnosticKind::ExternalReferenceResolves {
                    qualified_name: "hr.employees".into(),
                    target_kind: "table".into(),
                }
            )]
        );
    }

    #[test]
    fn a_view_named_like_an_external_foreign_key_target_leaves_the_foreign_key_external() {
        let mut service = EditOperationService::new(
            vec![schema_with_tables(
                "sch_sales",
                "sales",
                vec![external_fk_table(
                    "tbl_orders",
                    "orders",
                    "con_orders_fk",
                    "orders_fk",
                    "sales.v",
                    &["id"],
                )],
            )],
            Vec::new(),
        );

        service
            .apply(&view_create(
                "sales",
                simple_view("vw_v", "v", "sales.orders"),
            ))
            .unwrap();

        let ConstraintKind::ForeignKey {
            referenced_table, ..
        } = table_named(service.schemas(), "sales", "orders")
            .unwrap()
            .constraints()[0]
            .kind()
        else {
            unreachable!()
        };
        assert!(
            referenced_table.external(),
            "the reader resolves a foreign key against tables only"
        );
        load_files(&write_files(service.schemas(), service.extensions())).unwrap();
        // The impact graph resolves relations over a wider namespace than
        // the reader: it lists the foreign key as a dependent of the view.
        let report = crate::editing::analyze(
            service.schemas(),
            &EntityRef::new(name("sales"), name("v"), EntityKind::View).unwrap(),
        );
        assert!(
            report
                .dependents()
                .iter()
                .any(|dependent| dependent.entity().kind() == EntityKind::Constraint),
            "{report:?}"
        );
    }

    #[test]
    fn creating_a_target_reclassifies_the_reference_at_every_site() {
        // Partition parent.
        assert_reclassified(
            vec![schema_with_tables(
                "sch_sales",
                "sales",
                vec![partition_table("tbl_p", "p", "sales.parent")],
            )],
            Vec::new(),
            table_create(
                "sales",
                simple_table(
                    "tbl_parent",
                    "parent",
                    vec![simple_column("col_parent_id", "id")],
                ),
            ),
            |service| {
                table_named(service.schemas(), "sales", "p")
                    .unwrap()
                    .partition_of()
                    .unwrap()
                    .external()
            },
            &[table_ref("sales", "p")],
        );
        // Trigger function.
        assert_reclassified(
            vec![
                schema_with_tables(
                    "sch_sales",
                    "sales",
                    vec![table_with_trigger(
                        "tbl_orders",
                        "orders",
                        "util.audit",
                        None,
                    )],
                ),
                empty_schema("sch_util", "util"),
            ],
            Vec::new(),
            function_create("util", "fn_audit", "audit"),
            |service| {
                table_named(service.schemas(), "sales", "orders")
                    .unwrap()
                    .triggers()[0]
                    .function()
                    .external()
            },
            &[scoped_ref(
                "sales",
                "orders",
                "audit_trg",
                EntityKind::Trigger,
            )],
        );
        // Constraint trigger table: a view is a relation.
        assert_reclassified(
            vec![schema_with_tables(
                "sch_sales",
                "sales",
                vec![table_with_trigger(
                    "tbl_orders",
                    "orders",
                    "sales.audit",
                    Some("sales.watched"),
                )],
            )],
            Vec::new(),
            view_create(
                "sales",
                simple_view("vw_watched", "watched", "sales.orders"),
            ),
            |service| {
                table_named(service.schemas(), "sales", "orders")
                    .unwrap()
                    .triggers()[0]
                    .constraint_table()
                    .unwrap()
                    .external()
            },
            &[scoped_ref(
                "sales",
                "orders",
                "audit_trg",
                EntityKind::Trigger,
            )],
        );
        // View dependency.
        assert_reclassified(
            vec![schema_with_parts(
                "sch_sales",
                "sales",
                Vec::new(),
                Vec::new(),
                vec![external_view("vw_v", "v", "sales.base")],
                Vec::new(),
            )],
            Vec::new(),
            table_create(
                "sales",
                simple_table("tbl_base", "base", vec![simple_column("col_base_id", "id")]),
            ),
            |service| {
                schema_named_in(service.schemas(), "sales").views()[0].dependencies()[0].external()
            },
            &[EntityRef::new(name("sales"), name("v"), EntityKind::View).unwrap()],
        );
        // Materialized-view dependency.
        assert_reclassified(
            vec![schema_with_parts(
                "sch_sales",
                "sales",
                Vec::new(),
                Vec::new(),
                Vec::new(),
                vec![external_materialized_view("mv_m", "m", "sales.base")],
            )],
            Vec::new(),
            table_create(
                "sales",
                simple_table("tbl_base", "base", vec![simple_column("col_base_id", "id")]),
            ),
            |service| {
                schema_named_in(service.schemas(), "sales").materialized_views()[0].dependencies()
                    [0]
                .external()
            },
            &[EntityRef::new(name("sales"), name("m"), EntityKind::MaterializedView).unwrap()],
        );
    }

    #[test]
    fn re_creating_a_schema_after_a_detach_reclassifies_the_extension_and_reloads() {
        // OD-2 option (ii): deleting `public` detaches citext to external;
        // re-creating `public` reclassifies it, and the result loads.
        let mut service = EditOperationService::new(
            vec![empty_schema("sch_public", "public")],
            vec![hosted_extension("ext_citext", "citext", "public", false)],
        );
        service
            .apply(&EditOperation::Delete(EntityRef::for_schema(name(
                "public",
            ))))
            .unwrap();
        assert!(service.extensions()[0].install_schema().external());

        service
            .apply(&schema_create("sch_public_again", "public"))
            .unwrap();

        assert!(!service.extensions()[0].install_schema().external());
        load_files(&write_files(service.schemas(), service.extensions())).unwrap();
    }

    /// A model that carries a schema comment and every entity kind, with
    /// one external reference whose target is absent (it must stay
    /// external through any commit that does not create that target).
    fn every_kind_model() -> (Vec<SchemaModel>, Vec<Extension>) {
        let enum_type = EnumType::new(
            id("enum_status"),
            name("status"),
            vec!["open".into(), "closed".into()],
            Some("order state".into()),
        );
        let domain = DomainType::new(
            id("dom_positive"),
            name("positive_int"),
            data_type("integer"),
            None,
            true,
            None,
            Vec::new(),
            Some("a positive integer".into()),
        );
        let composite = CompositeType::new(
            id("comp_address"),
            name("address"),
            vec![CompositeAttribute::new(
                name("city"),
                data_type("text"),
                None,
                None,
            )],
            Some("a postal address".into()),
        );
        let procedure = Procedure::new(
            id("proc_run"),
            name("run_job"),
            Vec::new(),
            Language::new("sql").unwrap(),
            RoutineSecurity::Invoker,
            Vec::new(),
            SourceCode::new("SELECT 1").unwrap(),
            Some("runs the job".into()),
        );
        let sales = SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            Some("the sales schema".into()),
            vec![owned_sequence("seq_s", "s", "sales.nothing.id")],
            vec![enum_type],
            vec![domain],
            vec![composite],
            vec![
                simple_table("tbl_orders", "orders", vec![simple_column("col_o", "id")]),
                external_fk_table(
                    "tbl_payments",
                    "payments",
                    "con_pay_fk",
                    "pay_fk",
                    "hr.gone",
                    &["id"],
                ),
            ],
            vec![simple_view("vw_v", "v", "sales.orders")],
            vec![external_materialized_view("mv_m", "m", "other.gone")],
            vec![simple_function("fn_one", "one", "integer")],
            vec![procedure],
        );
        let hr = SchemaModel::new(
            id("sch_hr"),
            name("hr"),
            Some("the hr schema".into()),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        (
            vec![sales, hr],
            vec![hosted_extension("ext_citext", "citext", "sales", false)],
        )
    }

    fn schema_file_bytes(file_set: &crate::project::ProjectFileSet) -> Vec<(String, String)> {
        file_set
            .schemas()
            .iter()
            .map(|file| (file.path().to_string(), file.contents().to_string()))
            .collect()
    }

    #[test]
    fn a_commit_that_flips_nothing_leaves_every_schema_and_its_written_bytes_untouched() {
        let (schemas, extensions) = every_kind_model();
        let before = write_files(&schemas, &extensions);
        load_files(&before).expect("the starting model loads");

        // The pass itself rebuilds nothing: a Create that resolves no
        // reference leaves the model equal to its input.
        let operation = schema_create("sch_audit", "audit");
        let mut passed_schemas = schemas.clone();
        let mut passed_extensions = extensions.clone();
        let changed =
            reclassify_external_references(&mut passed_schemas, &mut passed_extensions, &operation)
                .unwrap();
        assert!(changed.is_empty(), "{changed:?}");
        assert_eq!(passed_schemas, schemas);
        assert_eq!(passed_extensions, extensions);

        // Through the service: the created schema is the only difference.
        let mut service = EditOperationService::new(schemas.clone(), extensions.clone());
        service.apply(&operation).unwrap();
        assert_eq!(&service.schemas()[..schemas.len()], schemas.as_slice());
        assert_eq!(service.schemas().len(), schemas.len() + 1);
        assert_eq!(service.extensions(), extensions.as_slice());
        let after = write_files(service.schemas(), service.extensions());
        let untouched = schema_file_bytes(&before);
        let written = schema_file_bytes(&after);
        for file in &untouched {
            assert!(written.contains(file), "{} was rewritten", file.0);
        }
        load_files(&after).expect("the committed model loads");
    }

    #[test]
    fn a_flip_in_one_schema_changes_that_reference_and_nothing_else_of_the_model() {
        let (schemas, extensions) = every_kind_model();
        let mut service = EditOperationService::new(schemas.clone(), extensions.clone());
        // Creating `hr.gone` resolves the payments foreign key.
        service
            .apply(&table_create(
                "hr",
                simple_table("tbl_gone", "gone", vec![simple_column("col_g", "id")]),
            ))
            .unwrap();

        let before = schema_named_in(&schemas, "sales");
        let after = schema_named_in(service.schemas(), "sales");
        assert_eq!(after.id(), before.id());
        assert_eq!(after.name(), before.name());
        assert_eq!(after.comment(), before.comment());
        assert_eq!(after.sequences(), before.sequences());
        assert_eq!(after.enum_types(), before.enum_types());
        assert_eq!(after.domain_types(), before.domain_types());
        assert_eq!(after.composite_types(), before.composite_types());
        assert_eq!(after.views(), before.views());
        assert_eq!(after.materialized_views(), before.materialized_views());
        assert_eq!(after.functions(), before.functions());
        assert_eq!(after.procedures(), before.procedures());
        assert_eq!(after.tables()[0], before.tables()[0]);
        let ConstraintKind::ForeignKey {
            referenced_table, ..
        } = after.tables()[1].constraints()[0].kind()
        else {
            unreachable!()
        };
        assert!(!referenced_table.external(), "the foreign key flipped");
        assert_eq!(service.extensions(), extensions.as_slice());
        assert_eq!(
            schema_named_in(service.schemas(), "hr").comment(),
            Some("the hr schema")
        );
    }

    // ---- Commit-time reader gate (plan step 21) ----

    fn internal_trigger(trigger_id: &str, function: &str) -> Trigger {
        Trigger::new(
            id(trigger_id),
            name("audit_trg"),
            TriggerTiming::After,
            vec![TriggerEvent::Insert],
            TriggerLevel::Row,
            Reference::new(function, false).unwrap(),
            Vec::new(),
            None,
            None,
            None,
            None,
            true,
            None,
            None,
        )
    }

    fn sales_orders_world() -> Vec<SchemaModel> {
        vec![schema_with_tables(
            "sch_sales",
            "sales",
            vec![simple_table(
                "tbl_orders",
                "orders",
                vec![simple_column("col_id", "id")],
            )],
        )]
    }

    /// The Error diagnostics of `report` as `(field, kind)` pairs.
    fn errors_of(report: &ValidationReport) -> Vec<(Option<&str>, &DiagnosticKind)> {
        report
            .diagnostics()
            .iter()
            .filter(|diagnostic| diagnostic.severity() == crate::editing::Severity::Error)
            .map(|diagnostic| (diagnostic.field(), diagnostic.kind()))
            .collect()
    }

    /// Applies `operation`, expects the commit to be refused as invalid, and
    /// checks that the schemas, the extensions and the history are untouched.
    fn refused_and_untouched(
        service: &mut EditOperationService,
        operation: &EditOperation,
    ) -> ValidationReport {
        let schemas = service.schemas().to_vec();
        let extensions = service.extensions().to_vec();
        let history_len = service.history().len();
        let report = expect_invalid(service.apply(operation));
        assert_eq!(service.schemas(), schemas.as_slice());
        assert_eq!(service.extensions(), extensions.as_slice());
        assert_eq!(service.history().len(), history_len);
        report
    }

    #[test]
    fn a_trigger_whose_internal_function_is_absent_is_refused_at_the_function_field() {
        let mut service = EditOperationService::new(sales_orders_world(), Vec::new());

        let report = refused_and_untouched(
            &mut service,
            &EditOperation::Create(EntityDraft::Trigger {
                schema: name("sales"),
                table: name("orders"),
                trigger: internal_trigger("trg_audit", "sales.fn"),
            }),
        );

        assert_eq!(
            errors_of(&report),
            vec![(
                Some("function"),
                &DiagnosticKind::MissingReference {
                    qualified_name: "sales.fn".into(),
                    target_kind: "function".into(),
                }
            )]
        );
    }

    #[test]
    fn an_extension_whose_internal_install_schema_is_absent_is_refused_at_the_install_schema_field()
    {
        let mut service = EditOperationService::new(sales_orders_world(), Vec::new());

        let report = refused_and_untouched(
            &mut service,
            &EditOperation::Create(EntityDraft::Extension(hosted_extension(
                "ext_citext",
                "citext",
                "public",
                false,
            ))),
        );

        assert_eq!(
            errors_of(&report),
            vec![(
                Some("installSchema"),
                &DiagnosticKind::MissingReference {
                    qualified_name: "public".into(),
                    target_kind: "schema".into(),
                }
            )]
        );
    }

    #[test]
    fn a_create_that_reuses_an_id_is_refused_without_a_field() {
        let mut service = EditOperationService::new(sales_orders_world(), Vec::new());

        let report = refused_and_untouched(
            &mut service,
            &table_create(
                "sales",
                simple_table("tbl_orders", "payments", vec![simple_column("col_p", "id")]),
            ),
        );

        assert_eq!(
            errors_of(&report),
            vec![(
                None,
                &DiagnosticKind::DuplicateEntityId {
                    id: "tbl_orders".into(),
                }
            )]
        );
    }

    #[test]
    fn an_unrelated_rename_commits_when_the_current_model_is_already_invalid() {
        let mut schemas = sales_orders_world();
        schemas[0] = SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            vec![Sequence::new(
                id("seq_s"),
                name("s"),
                data_type("bigint"),
                false,
                1,
                1,
                1,
                i64::MAX,
                1,
                false,
                Some(Reference::new("sales.t.c", false).unwrap()),
                None,
            )],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            schemas[0].tables().to_vec(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let mut service = EditOperationService::new(schemas, Vec::new());
        assert!(
            load_files(&write_files(service.schemas(), service.extensions())).is_err(),
            "the starting model is already refused by the reader"
        );

        service
            .apply(&table_update(
                "sales",
                "orders",
                simple_table(
                    "tbl_orders",
                    "orders_renamed",
                    vec![simple_column("col_id", "id")],
                ),
            ))
            .expect("the gate is off while the current model fails the reader");

        assert_eq!(
            service.schemas()[0].tables()[0].name().as_str(),
            "orders_renamed"
        );
        assert_eq!(service.history().len(), 2);
    }

    fn missing_reference(qualified_name: &str, target_kind: &str) -> DiagnosticKind {
        DiagnosticKind::MissingReference {
            qualified_name: qualified_name.into(),
            target_kind: target_kind.into(),
        }
    }

    fn internal_owned_sequence(sequence_id: &str, owned_by: &str) -> Sequence {
        Sequence::new(
            id(sequence_id),
            name("s"),
            data_type("bigint"),
            false,
            1,
            1,
            1,
            i64::MAX,
            1,
            false,
            Some(Reference::new(owned_by, false).unwrap()),
            None,
        )
    }

    fn internal_view(view_id: &str, dependency: &str) -> View {
        View::new(
            id(view_id),
            name("v"),
            vec![ViewColumn::new(name("total"), data_type("bigint"), None)],
            Definition::new("SELECT 1").unwrap(),
            vec![Reference::new(dependency, false).unwrap()],
            None,
            false,
            false,
            None,
        )
    }

    fn internal_materialized_view(view_id: &str, dependency: &str) -> MaterializedView {
        MaterializedView::new(
            id(view_id),
            name("mv"),
            vec![ViewColumn::new(name("total"), data_type("bigint"), None)],
            Definition::new("SELECT 1").unwrap(),
            vec![Reference::new(dependency, false).unwrap()],
            true,
            Vec::new(),
            None,
        )
    }

    fn internal_partition(table_id: &str, parent: &str) -> Table {
        Table::new(
            id(table_id),
            name("orders_p1"),
            None,
            false,
            vec![simple_column("col_p1", "id")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            Some(PartitionMembership::new(
                Reference::new(parent, false).unwrap(),
                "FOR VALUES IN (1)",
                false,
            )),
        )
    }

    /// Each free-text or structured reference field of a draft is refused at
    /// the field the entity's editor renders, in the namespace the field
    /// fixes, whichever draft kind carries it.
    #[test]
    fn every_reference_field_of_a_draft_is_refused_at_its_own_field_and_namespace() {
        let constraint_trigger = |constraint_table: &str| {
            let trigger = Trigger::new(
                id("trg_c"),
                name("audit_trg"),
                TriggerTiming::After,
                vec![TriggerEvent::Insert],
                TriggerLevel::Row,
                Reference::new("sales.fn", false).unwrap(),
                Vec::new(),
                None,
                None,
                None,
                None,
                true,
                Some(ConstraintTriggerDetails::new(
                    Deferrability::NotDeferrable,
                    Some(Reference::new(constraint_table, false).unwrap()),
                )),
                None,
            );
            EntityDraft::Trigger {
                schema: name("sales"),
                table: name("orders"),
                trigger,
            }
        };
        let mut schemas = sales_orders_world();
        schemas[0] = SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            schemas[0].tables().to_vec(),
            Vec::new(),
            Vec::new(),
            vec![simple_function("fn_f", "fn", "integer")],
            Vec::new(),
        );
        let cases: Vec<(&str, EntityDraft, &str, DiagnosticKind)> = vec![
            (
                "sequence ownedBy",
                EntityDraft::Sequence {
                    schema: name("sales"),
                    sequence: internal_owned_sequence("seq_s", "sales.orders.gone"),
                },
                "ownedBy",
                missing_reference("sales.orders.gone", "column"),
            ),
            (
                "view dependency",
                EntityDraft::View {
                    schema: name("sales"),
                    view: internal_view("vw_v", "sales.gone"),
                },
                "dependencies[0]",
                missing_reference("sales.gone", "relation"),
            ),
            (
                "materialized view dependency",
                EntityDraft::MaterializedView {
                    schema: name("sales"),
                    materialized_view: internal_materialized_view("mv_mv", "sales.gone"),
                },
                "dependencies[0]",
                missing_reference("sales.gone", "relation"),
            ),
            (
                "partition parent",
                EntityDraft::Partition {
                    schema: name("sales"),
                    parent_table: name("orders"),
                    partition: internal_partition("tbl_p1", "sales.gone"),
                },
                "partitionOf",
                missing_reference("sales.gone", "table"),
            ),
            (
                "constraint trigger table",
                constraint_trigger("sales.gone"),
                "constraintTable",
                missing_reference("sales.gone", "relation"),
            ),
            (
                "trigger nested in a table draft",
                EntityDraft::Table {
                    schema: name("sales"),
                    table: {
                        let trigger = internal_trigger("trg_nested", "sales.gone");
                        Table::new(
                            id("tbl_new"),
                            name("fresh"),
                            None,
                            false,
                            vec![simple_column("col_new", "id")],
                            Vec::new(),
                            Vec::new(),
                            vec![trigger],
                            RowSecurity::new(false, false),
                            Vec::new(),
                            None,
                            None,
                        )
                    },
                },
                "triggers[0].function",
                missing_reference("sales.gone", "function"),
            ),
        ];
        for (label, draft, field, kind) in cases {
            let mut service = EditOperationService::new(schemas.clone(), Vec::new());
            let report = refused_and_untouched(&mut service, &EditOperation::Create(draft));
            assert_eq!(errors_of(&report), vec![(Some(field), &kind)], "{label}");
        }
    }

    #[test]
    fn a_trigger_bound_to_a_procedure_name_is_refused_because_only_functions_bind_a_trigger() {
        let mut schemas = sales_orders_world();
        schemas[0] = SchemaModel::new(
            id("sch_sales"),
            name("sales"),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            schemas[0].tables().to_vec(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![simple_procedure("proc_p", "audit")],
        );
        let mut service = EditOperationService::new(schemas, Vec::new());

        let report = refused_and_untouched(
            &mut service,
            &EditOperation::Create(EntityDraft::Trigger {
                schema: name("sales"),
                table: name("orders"),
                trigger: internal_trigger("trg_audit", "sales.audit"),
            }),
        );

        assert_eq!(
            errors_of(&report),
            vec![(
                Some("function"),
                &missing_reference("sales.audit", "function")
            )]
        );
    }

    fn simple_procedure(procedure_id: &str, procedure_name: &str) -> Procedure {
        Procedure::new(
            id(procedure_id),
            name(procedure_name),
            Vec::new(),
            Language::new("plpgsql").unwrap(),
            RoutineSecurity::Invoker,
            Vec::new(),
            SourceCode::new("BEGIN END").unwrap(),
            None,
        )
    }

    /// A model whose `sales.orders` holds a trigger bound to the absent
    /// function `sales.gone`, and the reader's failure for it.
    fn candidate_with_a_dangling_trigger() -> (Vec<SchemaModel>, AssembledProjectError) {
        let mut schemas = sales_orders_world();
        let table = Table::new(
            id("tbl_orders"),
            name("orders"),
            None,
            false,
            vec![simple_column("col_id", "id")],
            Vec::new(),
            Vec::new(),
            vec![internal_trigger("trg_audit", "sales.gone")],
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        );
        schemas[0] = schema_with_tables("sch_sales", "sales", vec![table]);
        let violation = validate_model(&schemas, &[]).unwrap_err();
        (schemas, violation)
    }

    #[test]
    fn a_failure_outside_the_drafted_entity_carries_no_field() {
        let (schemas, violation) = candidate_with_a_dangling_trigger();
        let other = EditOperation::Create(EntityDraft::View {
            schema: name("sales"),
            view: internal_view("vw_v", "sales.orders"),
        });

        let report = reader_refusal(&violation, &other, &schemas, &[]);

        assert_eq!(
            errors_of(&report),
            vec![(None, &missing_reference("sales.gone", "function"))]
        );
    }

    #[test]
    fn a_failure_inside_the_drafted_table_is_anchored_at_the_nested_field() {
        let (schemas, violation) = candidate_with_a_dangling_trigger();
        let update = table_update("sales", "orders", schemas[0].tables()[0].clone());

        let report = reader_refusal(&violation, &update, &schemas, &[]);

        assert_eq!(
            errors_of(&report),
            vec![(
                Some("triggers[0].function"),
                &missing_reference("sales.gone", "function")
            )]
        );
    }

    #[test]
    fn a_failure_in_another_file_at_the_same_pointer_is_not_anchored() {
        let (broken, _) = candidate_with_a_dangling_trigger();
        // `hr.accounts` holds the failing trigger at `/tables/0/triggers/0`;
        // the drafted table is `sales.orders`, also at `/tables/0`, in
        // another file.
        let mut hr_table = broken[0].tables()[0].clone();
        hr_table = Table::new(
            id("tbl_accounts"),
            name("accounts"),
            None,
            false,
            hr_table.columns().to_vec(),
            Vec::new(),
            Vec::new(),
            vec![internal_trigger("trg_hr", "hr.gone")],
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        );
        let schemas = vec![
            schema_with_tables(
                "sch_sales",
                "sales",
                vec![simple_table(
                    "tbl_orders",
                    "orders",
                    vec![simple_column("col_o", "id")],
                )],
            ),
            schema_with_tables("sch_hr", "hr", vec![hr_table]),
        ];
        let violation = validate_model(&schemas, &[]).unwrap_err();
        let update = table_update("sales", "orders", schemas[0].tables()[0].clone());

        let report = reader_refusal(&violation, &update, &schemas, &[]);

        assert_eq!(
            errors_of(&report),
            vec![(None, &missing_reference("hr.gone", "function"))]
        );
    }

    #[test]
    fn a_failure_in_a_sibling_whose_index_extends_the_drafted_one_is_not_anchored() {
        // Twelve tables: the drafted `tables[1]` is a textual prefix of the
        // failing `tables[10]`'s pointer.
        let mut tables: Vec<Table> = (0..12)
            .map(|index| {
                simple_table(
                    &format!("tbl_{index}"),
                    &format!("t{index}"),
                    vec![simple_column(&format!("col_{index}"), "id")],
                )
            })
            .collect();
        tables[10] = Table::new(
            id("tbl_10"),
            name("t10"),
            None,
            false,
            tables[10].columns().to_vec(),
            Vec::new(),
            Vec::new(),
            vec![internal_trigger("trg_10", "sales.gone")],
            RowSecurity::new(false, false),
            Vec::new(),
            None,
            None,
        );
        let schemas = vec![schema_with_tables("sch_sales", "sales", tables)];
        let violation = validate_model(&schemas, &[]).unwrap_err();
        let update = table_update("sales", "t1", schemas[0].tables()[1].clone());

        let report = reader_refusal(&violation, &update, &schemas, &[]);

        assert_eq!(
            errors_of(&report),
            vec![(None, &missing_reference("sales.gone", "function"))]
        );
    }

    #[test]
    fn a_delete_and_a_schema_draft_never_anchor() {
        let (schemas, violation) = candidate_with_a_dangling_trigger();
        let delete = EditOperation::Delete(
            EntityRef::new(name("sales"), name("orders"), EntityKind::Table).unwrap(),
        );
        let schema_update = EditOperation::Update {
            target: EntityRef::for_schema(name("sales")),
            draft: EntityDraft::Schema(SchemaDraft::new(id("sch_sales"), name("sales"), None)),
        };

        for operation in [delete, schema_update] {
            let report = reader_refusal(&violation, &operation, &schemas, &[]);
            assert_eq!(
                errors_of(&report),
                vec![(None, &missing_reference("sales.gone", "function"))]
            );
        }
    }

    #[test]
    fn a_foreign_key_failure_maps_to_the_referenced_table_and_column_kinds() {
        let fk_table = |referenced: &str, columns: &[&str]| {
            Table::new(
                id("tbl_child"),
                name("child"),
                None,
                false,
                vec![simple_column("col_child_id", "id")],
                vec![Constraint::new(
                    id("con_fk"),
                    name("child_fk"),
                    ConstraintKind::ForeignKey {
                        columns: vec!["id".into()],
                        referenced_table: Reference::new(referenced, false).unwrap(),
                        referenced_columns: columns.iter().map(|c| (*c).into()).collect(),
                        on_delete: DeleteAction::NoAction,
                        on_update: ReferentialAction::NoAction,
                        match_type: MatchType::Simple,
                        deferrability: Deferrability::NotDeferrable,
                        not_valid: false,
                    },
                )],
                Vec::new(),
                Vec::new(),
                RowSecurity::new(false, false),
                Vec::new(),
                None,
                None,
            )
        };
        let parent = simple_table("tbl_orders", "orders", vec![simple_column("col_id", "id")]);
        let cases = [
            (
                fk_table("sales.gone", &["id"]),
                DiagnosticKind::MissingReferencedTable {
                    qualified_name: "sales.gone".into(),
                },
                "constraints[0].referencedTable",
            ),
            (
                fk_table("sales.orders", &["nope"]),
                DiagnosticKind::MissingReferencedColumn {
                    qualified_name: "sales.orders".into(),
                    column: "nope".into(),
                },
                "constraints[0].referencedColumns[0]",
            ),
        ];
        for (child, kind, field) in cases {
            let schemas = vec![schema_with_tables(
                "sch_sales",
                "sales",
                vec![parent.clone(), child.clone()],
            )];
            let violation = validate_model(&schemas, &[]).unwrap_err();

            let report = reader_refusal(
                &violation,
                &table_update("sales", "child", child),
                &schemas,
                &[],
            );

            assert_eq!(errors_of(&report), vec![(Some(field), &kind)]);
        }
    }

    #[test]
    fn a_json_pointer_suffix_becomes_the_field_path_grammar() {
        assert_eq!(pointer_to_field_path("function"), "function");
        assert_eq!(pointer_to_field_path("dependencies/2"), "dependencies[2]");
        assert_eq!(
            pointer_to_field_path("constraints/1/referencedColumns/0"),
            "constraints[1].referencedColumns[0]"
        );
        assert_eq!(
            pointer_to_field_path("triggers/0/constraintTable"),
            "triggers[0].constraintTable"
        );
    }
}
