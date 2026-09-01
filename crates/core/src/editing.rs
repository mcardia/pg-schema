//! `editing` — the model-editing bounded context: typed create / update /
//! delete operations over the in-memory ADR-007 model (ADR-003: all
//! editing semantics live in the pure domain core). This task
//! (`specs/model-editing/tasks.md` task 1) lands only the edit-operation
//! catalog — [`catalog`]'s own module docs name the coverage. Validation,
//! apply, impact analysis, and ADR-011 snapshot commit are later tasks
//! in the same feature.

mod catalog;

pub use catalog::{EditOperation, EntityDraft, EntityKind, EntityRef, EntityRefError, SchemaDraft};
