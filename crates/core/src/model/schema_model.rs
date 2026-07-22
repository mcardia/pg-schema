//! [`SchemaModel`]: the per-schema model file's own top-level aggregate —
//! `docs/reference/model-files.md`'s Per-schema model file section:
//! `formatVersion`, `id`, `name`, `comment`, plus every one of the nine
//! top-level entity-array fields that document defines (`sequences`,
//! `enumTypes`, `domainTypes`, `compositeTypes`, `tables`, `views`,
//! `materializedViews`, `functions`, `procedures`). `crate::model`'s own
//! module docs named this the one piece the entity types built across
//! `specs/reverse-engineering/tasks.md` tasks 2-5 deliberately left
//! unbuilt — "the aggregate needs assembly logic this module does not
//! own, so its construction is deferred to whichever later task first
//! needs it" — and task 7 (`reverse_engineering::orchestrator`) is that
//! task: its assembly step is exactly what turns one
//! [`super::super::reverse_engineering::ExtractedSchema`] into one of
//! these.
//!
//! Constraints, indexes, triggers, and RLS policies are not fields here —
//! model-files.md nests every one of them under [`super::Table`], and
//! extensions are not here either, being database-scoped rather than
//! schema-scoped (recorded in the manifest instead, owned by
//! `specs/project-save-load/`) — this type's field list mirrors the
//! Per-schema model file table exactly, no more and no less.
//!
//! ## `id` is caller-supplied, not minted here
//!
//! [`SchemaModel::new`] takes `id: `[`super::EntityId`]` as a plain
//! parameter rather than deriving it internally. Model-files.md's own
//! Identity section, and `EntityId`'s own module docs, fix only that the
//! field exists, is a non-blank string, and is stable for the entity's
//! lifetime — "the algorithm that assigns and stabilizes it (OID-anchored
//! where PostgreSQL provides one, the rename-vs-drop+add heuristic) is
//! the merge service's concern (`specs/reverse-engineering/tasks.md` task
//! 8), not a shape question." Baking a minting algorithm into this type
//! would make it a shape question; keeping `id` a plain constructor input
//! keeps this type equally usable by task 7's first-import minting (see
//! `reverse_engineering::orchestrator`'s own docs for that seam) and by
//! task 8's later re-import identity rules, without either one requiring
//! a change here.
//!
//! ## `formatVersion` is always `1` for a freshly assembled model
//!
//! model-files.md: "`formatVersion` ... `1` is the only value this
//! document currently defines." Every [`SchemaModel`] this module can
//! build is freshly assembled from a live import, never loaded from a
//! file, so [`SchemaModel::format_version`] always reports
//! [`SchemaModel::CURRENT_FORMAT_VERSION`] rather than taking it as a
//! constructor parameter — there is currently no second value it could
//! legally hold. A future loader (`specs/project-save-load/`, which owns
//! "the full versioning policy: unknown-field tolerance, migration on
//! load") is free to extend this type if it ever needs to represent an
//! on-disk file whose version differs from current; nothing here forecloses
//! that, and nothing here anticipates it either (YAGNI).
//!
//! ## No aggregate-level validation
//!
//! spec.md's Model handoff exception ("Model validation failure after
//! import: import rejected with diagnostics") names a failure mode this
//! type does not implement a check for: every field here is already a
//! pre-validated value type ([`super::EntityId`], [`super::ObjectName`],
//! and the entity types themselves all validate their own invariants at
//! construction, tasks 2-5) — there is no additional cross-cutting
//! invariant this aggregate could fail to uphold that Rust's type system
//! does not already enforce by construction. This exception's real target
//! is a *loaded* file that fails schema validation on read
//! (`specs/project-save-load/`'s concern once it owns loading) — not a
//! freshly assembled, in-memory import, which cannot be structurally
//! invalid.

use super::{
    CompositeType, DomainType, EntityId, EnumType, Function, MaterializedView, ObjectName,
    Procedure, Sequence, Table, View,
};

/// One database schema's complete, freshly assembled ADR-007 model —
/// model-files.md's Per-schema model file top-level shape. See the module
/// docs for why `id` is a plain input and `formatVersion` is not.
#[derive(Debug, Clone, PartialEq)]
pub struct SchemaModel {
    id: EntityId,
    name: ObjectName,
    comment: Option<String>,
    sequences: Vec<Sequence>,
    enum_types: Vec<EnumType>,
    domain_types: Vec<DomainType>,
    composite_types: Vec<CompositeType>,
    tables: Vec<Table>,
    views: Vec<View>,
    materialized_views: Vec<MaterializedView>,
    functions: Vec<Function>,
    procedures: Vec<Procedure>,
}

impl SchemaModel {
    /// The only `formatVersion` value this document currently defines
    /// (module docs above).
    pub const CURRENT_FORMAT_VERSION: u32 = 1;

    // Flat record, no cross-field relationship to group away —
    // `Table::new`'s `#[allow]` comment (`table.rs`) states the general
    // policy this follows.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: EntityId,
        name: ObjectName,
        comment: Option<String>,
        sequences: Vec<Sequence>,
        enum_types: Vec<EnumType>,
        domain_types: Vec<DomainType>,
        composite_types: Vec<CompositeType>,
        tables: Vec<Table>,
        views: Vec<View>,
        materialized_views: Vec<MaterializedView>,
        functions: Vec<Function>,
        procedures: Vec<Procedure>,
    ) -> Self {
        Self {
            id,
            name,
            comment,
            sequences,
            enum_types,
            domain_types,
            composite_types,
            tables,
            views,
            materialized_views,
            functions,
            procedures,
        }
    }

    /// Always [`SchemaModel::CURRENT_FORMAT_VERSION`] (module docs above).
    pub fn format_version(&self) -> u32 {
        Self::CURRENT_FORMAT_VERSION
    }

    /// Merge identity for the schema itself (Identity, model-files.md).
    pub fn id(&self) -> &EntityId {
        &self.id
    }

    /// The database schema name, unqualified — this model *is* that
    /// schema.
    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    /// `COMMENT ON SCHEMA`, or `None` if none.
    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }

    /// Standalone sequences only (Modeling conventions: One object, one
    /// place). May be empty.
    pub fn sequences(&self) -> &[Sequence] {
        &self.sequences
    }

    pub fn enum_types(&self) -> &[EnumType] {
        &self.enum_types
    }

    pub fn domain_types(&self) -> &[DomainType] {
        &self.domain_types
    }

    pub fn composite_types(&self) -> &[CompositeType] {
        &self.composite_types
    }

    /// Includes partitioned tables and their partitions as ordinary
    /// entries. May be empty.
    pub fn tables(&self) -> &[Table] {
        &self.tables
    }

    pub fn views(&self) -> &[View] {
        &self.views
    }

    pub fn materialized_views(&self) -> &[MaterializedView] {
        &self.materialized_views
    }

    pub fn functions(&self) -> &[Function] {
        &self.functions
    }

    pub fn procedures(&self) -> &[Procedure] {
        &self.procedures
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn enum_type(value: &str) -> EnumType {
        EnumType::new(
            id(&format!("enm_{value}")),
            name(value),
            vec!["a".to_string(), "b".to_string()],
            None,
        )
    }

    #[test]
    fn exposes_its_own_identity_and_metadata() {
        let schema = SchemaModel::new(
            id("sch_hr"),
            name("hr"),
            Some("Employees and departments".to_string()),
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        );

        assert_eq!(schema.id().as_str(), "sch_hr");
        assert_eq!(schema.name().as_str(), "hr");
        assert_eq!(schema.comment(), Some("Employees and departments"));
        assert_eq!(schema.format_version(), SchemaModel::CURRENT_FORMAT_VERSION);
        assert_eq!(schema.format_version(), 1);
    }

    #[test]
    fn a_schema_with_no_comment_exposes_none() {
        let schema = SchemaModel::new(
            id("sch_hr"),
            name("hr"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        );

        assert_eq!(schema.comment(), None);
    }

    #[test]
    fn a_fresh_schema_has_no_entities_in_any_array() {
        let schema = SchemaModel::new(
            id("sch_hr"),
            name("hr"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        );

        assert!(schema.sequences().is_empty());
        assert!(schema.enum_types().is_empty());
        assert!(schema.domain_types().is_empty());
        assert!(schema.composite_types().is_empty());
        assert!(schema.tables().is_empty());
        assert!(schema.views().is_empty());
        assert!(schema.materialized_views().is_empty());
        assert!(schema.functions().is_empty());
        assert!(schema.procedures().is_empty());
    }

    #[test]
    fn exposes_the_entity_arrays_it_was_given_and_preserves_their_order() {
        let schema = SchemaModel::new(
            id("sch_hr"),
            name("hr"),
            None,
            vec![],
            vec![enum_type("employee_role"), enum_type("employee_status")],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        );

        let names: Vec<&str> = schema
            .enum_types()
            .iter()
            .map(|e| e.name().as_str())
            .collect();
        assert_eq!(names, ["employee_role", "employee_status"]);
    }
}
