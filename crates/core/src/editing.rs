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
//! procedure, and trigger apply. This task (task 11) landed sequence,
//! enum, domain, and composite apply (update by draft EntityId; domain
//! CHECK constraints travel with the domain draft; sequence `ownedBy`
//! is not rewritten; expressions are not parsed). This task (task 12)
//! lands extension, partition, and RLS-policy apply (extensions mutate
//! a database-scoped list, not a schema array; partitions are `Table`
//! values appended to `SchemaModel.tables()`; RLS-policy apply does not
//! change table `rowSecurity` flags). This task (task 13) lands the
//! analyze half of C4 `ImpactAnalyzer` — dependents from the
//! cross-reference graph. This task (task 14) lands [`cascade`]:
//! consistent delete of a target and its dependents so the model never
//! holds dangling references; schema delete is full-content impact;
//! external refs are informational. This task (task 15) lands the C4
//! [`commit::EditOperationService`] pipeline: validate → apply to a
//! candidate → commit exactly one ADR-011 snapshot. Snapshot `T` is
//! schemas + extensions ([`commit::ModelSnapshot`]); layout join is a
//! later consumer (task 23 / the existing undo-history UI). This task
//! (task 16) lands property tests that any successful edit sequence
//! leaves a valid, saveable ADR-007 model.

mod apply;
mod catalog;
mod commit;
mod impact;
mod rename;
mod validation;

#[cfg(test)]
mod proptest_validity;

pub use apply::{
    ApplyCompositeError, ApplyConstraintError, ApplyDomainError, ApplyEnumError,
    ApplyExtensionError, ApplyFunctionError, ApplyIndexError, ApplyMaterializedViewError,
    ApplyPartitionError, ApplyProcedureError, ApplyRlsPolicyError, ApplySchemaError,
    ApplySequenceError, ApplyTableColumnError, ApplyTriggerError, ApplyViewError, apply_column,
    apply_composite, apply_constraint, apply_domain, apply_enum, apply_extension, apply_function,
    apply_index, apply_materialized_view, apply_partition, apply_procedure, apply_rls_policy,
    apply_schema, apply_sequence, apply_table, apply_trigger, apply_view,
};
pub use catalog::{EditOperation, EntityDraft, EntityKind, EntityRef, EntityRefError, SchemaDraft};
pub use commit::{CommitError, CommitOutcome, EditOperationService, ModelSnapshot, SnapshotId};
pub use impact::{DependencyKind, Dependent, ImpactReport, analyze, cascade};
pub(crate) use rename::is_bare_identifier;
pub(crate) use validation::input_argument_types;
pub use validation::{
    Diagnostic, DiagnosticKind, FieldPath, MAX_IDENTIFIER_BYTES, Severity, ValidationReport,
    validate_contradictory_definitions, validate_identifier, validate_name_uniqueness,
};
