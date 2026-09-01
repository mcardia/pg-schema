//! `editing` — the model-editing bounded context: typed create / update /
//! delete operations over the in-memory ADR-007 model (ADR-003: all
//! editing semantics live in the pure domain core). Task 1 landed the
//! edit-operation catalog. Task 2 landed the identifier slice of the
//! validation engine. Task 3 landed namespace-aware name uniqueness.
//! Task 4 landed contradictory-definition checks and the field-path
//! grammar [`validation::FieldPath`] produces for C4 `Diagnostic.field`.
//! This task (`specs/model-editing/tasks.md` task 5) lands the schema
//! create / rename apply function. Schema delete, other entity apply,
//! impact analysis, and ADR-011 snapshot commit are later tasks in the
//! same feature.

mod apply;
mod catalog;
mod validation;

pub use apply::{ApplySchemaError, apply_schema};
pub use catalog::{EditOperation, EntityDraft, EntityKind, EntityRef, EntityRefError, SchemaDraft};
pub use validation::{
    Diagnostic, DiagnosticKind, FieldPath, MAX_IDENTIFIER_BYTES, Severity, ValidationReport,
    validate_contradictory_definitions, validate_identifier, validate_name_uniqueness,
};
