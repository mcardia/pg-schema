//! `editing` — the model-editing bounded context: typed create / update /
//! delete operations over the in-memory ADR-007 model (ADR-003: all
//! editing semantics live in the pure domain core). Task 1 landed the
//! edit-operation catalog. Task 2 landed the identifier slice of the
//! validation engine. Task 3 landed namespace-aware name uniqueness.
//! Task 4 landed contradictory-definition checks and the field-path
//! grammar [`validation::FieldPath`] produces for C4 `Diagnostic.field`.
//! Task 5 landed the schema create / rename apply function. Task 6 landed
//! table and column apply. Task 7 landed constraint apply. Task 8 landed
//! index apply. Task 9 landed view and materialized-view apply. This
//! task (`specs/model-editing/tasks.md` task 10) landed function,
//! procedure, and trigger apply. This task (task 11) lands sequence,
//! enum, domain, and composite apply (update by draft EntityId; domain
//! CHECK constraints travel with the domain draft; sequence `ownedBy`
//! is not rewritten; expressions are not parsed). Cascade delete,
//! remaining entity apply, impact analysis, and ADR-011 snapshot
//! commit are later tasks in the same feature.

mod apply;
mod catalog;
mod validation;

pub use apply::{
    ApplyCompositeError, ApplyConstraintError, ApplyDomainError, ApplyEnumError,
    ApplyFunctionError, ApplyIndexError, ApplyMaterializedViewError, ApplyProcedureError,
    ApplySchemaError, ApplySequenceError, ApplyTableColumnError, ApplyTriggerError, ApplyViewError,
    apply_column, apply_composite, apply_constraint, apply_domain, apply_enum, apply_function,
    apply_index, apply_materialized_view, apply_procedure, apply_schema, apply_sequence,
    apply_table, apply_trigger, apply_view,
};
pub use catalog::{EditOperation, EntityDraft, EntityKind, EntityRef, EntityRefError, SchemaDraft};
pub use validation::{
    Diagnostic, DiagnosticKind, FieldPath, MAX_IDENTIFIER_BYTES, Severity, ValidationReport,
    validate_contradictory_definitions, validate_identifier, validate_name_uniqueness,
};
