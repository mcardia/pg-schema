//! `editing` — the model-editing bounded context: typed create / update /
//! delete operations over the in-memory ADR-007 model (ADR-003: all
//! editing semantics live in the pure domain core). Task 1 landed the
//! edit-operation catalog. This task (`specs/model-editing/tasks.md`
//! task 2) lands the identifier slice of the validation engine —
//! [`validation`]'s own module docs name the coverage. Namespace
//! uniqueness, contradictory-definition checks, apply, impact analysis,
//! and ADR-011 snapshot commit are later tasks in the same feature.

mod catalog;
mod validation;

pub use catalog::{EditOperation, EntityDraft, EntityKind, EntityRef, EntityRefError, SchemaDraft};
pub use validation::{
    Diagnostic, DiagnosticKind, MAX_IDENTIFIER_BYTES, Severity, ValidationReport,
    validate_identifier,
};
