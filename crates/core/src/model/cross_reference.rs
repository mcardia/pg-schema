//! [`CrossReferenceGraph`]: resolves a [`Reference`]'s `external` flag
//! against the entities an import selection actually assembled, and
//! exposes the two lookup directions spec.md's Entity extraction
//! functional requirement implies but no single entity's own fields can
//! answer alone — "what does entity X reference" and "what references
//! entity X".
//!
//! ## Not a new section of the per-schema model file
//!
//! model-files.md's own coverage checklist is explicit that FKs,
//! trigger→function, index→columns, partition→parent, and view
//! dependencies "are covered by the reference shape … and appear inline
//! on the entities that carry them … rather than as one separate graph
//! structure, since every such reference is already a field of the
//! entity that owns it." This module does not contradict that: it adds
//! no field to any entity and no new top-level array to the per-schema
//! JSON shape. It is the runtime mechanism that *computes* the
//! `external` value a [`Reference`] field ultimately carries — until
//! now, every [`Reference`] in this codebase's own tests was built with
//! a literal, hand-picked `external` bool ([`Reference::new`]'s own
//! tests, and every other model entity's tests that carry a
//! `Reference`-typed field) — plus a queryable index over those
//! resolved edges, both consumed by the import assembly step
//! (`specs/reverse-engineering/tasks.md` task 7) that has never existed
//! before this task.
//!
//! ## `index → columns` carries no edge here
//!
//! model-files.md's own Index/exclusion-element shape (`columns`/
//! `elements`, `index.rs`/`constraint.rs`) already resolves a column
//! pointer as a plain `column: Option<String>` scoped to the owning
//! index or exclusion element (`ColumnOrExpression`) — never a
//! [`Reference`]. Modeling conventions' own rule is explicit about why:
//! the reference shape is reserved "for pointers that can plausibly name
//! an object outside the current entity, table, or schema file," and an
//! index's own column list never does. [`CrossReferenceKind`] therefore
//! has no `IndexColumn`/similar variant, and this module never inspects
//! [`super::Index`]/[`super::IndexColumn`] at all — confirmed against
//! both model-files.md's Coverage checklist section and the absence of
//! any `Reference` field on [`super::IndexColumn`]/[`super::Index`]
//! themselves.
//!
//! ## Resolution: qualified-name membership, not schema-name membership
//!
//! model-files.md's `external` row states the rule as two equivalent
//! readings of the same fact: `false` "when the target has its own entry
//! somewhere in this project (its schema was part of the import
//! selection)"; `true` when it "lies outside the selected schemas and
//! therefore has no entry anywhere in this project." This module
//! implements the first, stronger reading literally — `external` is
//! decided by whether the target's own qualified name was registered as
//! an entity this import actually assembled ([`CrossReferenceGraph::register_entity`]),
//! not by comparing schema-name prefixes — which also is what makes
//! [`CrossReferenceGraph::references_to`]/[`CrossReferenceGraph::references_from`]
//! possible at all: a schema-only membership test could resolve
//! `external` but could never answer "what references X".
//!
//! ## Registration and recording are order-independent
//!
//! [`CrossReferenceGraph::record`] never resolves `external` at call
//! time; every accessor ([`CrossReferenceGraph::references_from`],
//! [`CrossReferenceGraph::references_to`],
//! [`CrossReferenceGraph::external_reference_notices`]) resolves it
//! fresh, against whatever entities are registered at query time. A
//! caller assembling a schema's entities and this graph's edges together
//! (task 7) therefore never has to sequence "register every entity
//! first, then record every edge" — either order, or edges and
//! registrations interleaved, produces the same resolved result.
//!
//! Like [`Reference`] itself, every key in this graph — sources,
//! targets, the known-entity registry — is a qualified name, never an
//! [`super::EntityId`]: Modeling conventions' own rationale for
//! `Reference` ("a reference is resolved fresh within one import
//! snapshot, never carried across re-imports the way an entity's own
//! `id` is") applies identically to the graph built over those
//! references.
//!
//! ## Registration is partitioned by PostgreSQL catalog namespace
//!
//! PostgreSQL allows a relation (`pg_class`: table, view, materialized
//! view, sequence) and a routine (`pg_proc`: function, procedure) to
//! share the identical schema-qualified name — confirmed live,
//! `CREATE TABLE x.widget` and `CREATE FUNCTION x.widget()` coexist in
//! the same schema without conflict. A single flat known-entity registry
//! keyed only by qualified name would therefore let a
//! [`CrossReferenceKind::TriggerFunction`] edge resolve against a
//! same-named relation's registration, or vice versa. [`EntityNamespace`]
//! partitions [`CrossReferenceGraph::register_entity`]'s registrations
//! — and every lookup against them — into the two namespaces PostgreSQL
//! itself keeps separate: [`CrossReferenceKind::TriggerFunction`] is the
//! one kind whose target is a routine and resolves only against
//! [`EntityNamespace::Routine`] registrations; every other kind's target
//! is a relation (or, for [`CrossReferenceKind::SequenceOwnedBy`], a
//! column of one) and resolves only against [`EntityNamespace::Relation`]
//! registrations.

use super::{Reference, is_blank};
use std::collections::HashSet;
use thiserror::Error;

/// Which field on the owning entity a recorded edge represents —
/// spec.md's Entity extraction list, minus index→columns (this module's
/// own docs above explain why that one carries no edge).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrossReferenceKind {
    /// [`super::ConstraintKind::ForeignKey`]'s `referenced_table`.
    ForeignKey,
    /// [`super::Trigger`]'s `function`.
    TriggerFunction,
    /// [`super::ConstraintTriggerDetails`]'s `constraint_table`.
    ConstraintTriggerTable,
    /// [`super::PartitionMembership`]'s `parent` (`partitionOf`).
    PartitionParent,
    /// [`super::View`]/[`super::MaterializedView`]'s `dependencies`.
    ViewDependency,
    /// [`super::Sequence`]'s `owned_by`.
    SequenceOwnedBy,
}

impl CrossReferenceKind {
    /// Which [`EntityNamespace`] this kind's target lives in (module docs
    /// above: Registration is partitioned by PostgreSQL catalog
    /// namespace). Exhaustive rather than a catch-all default, so a
    /// future variant forces a deliberate choice here too.
    fn target_namespace(self) -> EntityNamespace {
        match self {
            CrossReferenceKind::TriggerFunction => EntityNamespace::Routine,
            CrossReferenceKind::ForeignKey
            | CrossReferenceKind::ConstraintTriggerTable
            | CrossReferenceKind::PartitionParent
            | CrossReferenceKind::ViewDependency
            | CrossReferenceKind::SequenceOwnedBy => EntityNamespace::Relation,
        }
    }
}

/// The PostgreSQL catalog namespace a registered entity belongs to
/// (module docs above: Registration is partitioned by PostgreSQL catalog
/// namespace).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntityNamespace {
    /// `pg_class`: table, view, materialized view, sequence — and, for
    /// [`CrossReferenceKind::SequenceOwnedBy`], the owned column's own
    /// table.
    Relation,
    /// `pg_proc`: function, procedure.
    Routine,
}

/// [`CrossReferenceGraph::record`] construction failures.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CrossReferenceError {
    /// The owning entity's own qualified name was empty (or only
    /// whitespace).
    #[error("cross-reference source qualified name must not be blank")]
    BlankSource,
    /// The referenced target's qualified name was empty (or only
    /// whitespace).
    #[error("cross-reference target qualified name must not be blank")]
    BlankTarget,
    /// The registered entity's own qualified name was empty (or only
    /// whitespace).
    #[error("cross-reference entity qualified name must not be blank")]
    BlankEntityName,
}

/// One edge, resolved against the graph's known-entity registry at the
/// moment it is returned: `source` is the qualified name of the entity
/// that owns the pointer (a table, view, materialized view, or
/// sequence), `kind` says which of its fields the pointer came from, and
/// `target` is the fully resolved [`Reference`] — `external` computed,
/// never a caller-supplied literal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedReference {
    source: String,
    kind: CrossReferenceKind,
    target: Reference,
}

impl ResolvedReference {
    /// The qualified name of the entity that owns this pointer.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Which field on the owning entity this edge represents.
    pub fn kind(&self) -> CrossReferenceKind {
        self.kind
    }

    /// The resolved target, `external` computed against the graph's
    /// known-entity registry.
    pub fn target(&self) -> &Reference {
        &self.target
    }
}

/// spec.md's Entity extraction exception, made concrete: "an object
/// referencing an entity outside the selected schemas: reference
/// recorded as external, reported as an informational notice." One
/// entry per edge whose target the graph could not find among its
/// registered entities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalReferenceNotice {
    source: String,
    kind: CrossReferenceKind,
    target_qualified_name: String,
}

impl ExternalReferenceNotice {
    /// The qualified name of the entity whose pointer resolved external.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Which field on the owning entity this edge represents.
    pub fn kind(&self) -> CrossReferenceKind {
        self.kind
    }

    /// The unresolved target's own qualified name (Modeling conventions:
    /// References between entities — it "has no entry anywhere in this
    /// project", so there is no [`super::EntityId`] to report instead).
    pub fn target_qualified_name(&self) -> &str {
        &self.target_qualified_name
    }
}

/// One recorded edge, before resolution — `target_qualified_name` is
/// intentionally not yet a [`Reference`]: resolving `external` happens
/// lazily, at query time (module docs above).
#[derive(Debug, Clone, PartialEq, Eq)]
struct CrossReferenceRecord {
    source: String,
    kind: CrossReferenceKind,
    target_qualified_name: String,
}

/// The cross-reference graph over one import selection's assembled
/// entities (module docs above). A known-entity registry plus every
/// recorded edge; every accessor resolves `external` fresh against the
/// registry as it stands when called.
#[derive(Debug, Clone, Default)]
pub struct CrossReferenceGraph {
    known_relations: HashSet<String>,
    known_routines: HashSet<String>,
    edges: Vec<CrossReferenceRecord>,
}

impl CrossReferenceGraph {
    /// An empty graph: nothing known, nothing recorded.
    pub fn new() -> Self {
        Self::default()
    }

    /// The known-entity registry for `namespace`.
    fn known_set(&self, namespace: EntityNamespace) -> &HashSet<String> {
        match namespace {
            EntityNamespace::Relation => &self.known_relations,
            EntityNamespace::Routine => &self.known_routines,
        }
    }

    /// The known-entity registry for `namespace`, mutably.
    fn known_set_mut(&mut self, namespace: EntityNamespace) -> &mut HashSet<String> {
        match namespace {
            EntityNamespace::Relation => &mut self.known_relations,
            EntityNamespace::Routine => &mut self.known_routines,
        }
    }

    /// Registers `qualified_name` as an entity this import selection
    /// actually assembled, within `namespace` — a table, view,
    /// materialized view, sequence, or (for
    /// [`CrossReferenceKind::SequenceOwnedBy`]) a column, in its own
    /// `schema.object`/`schema.object.column` form, for
    /// [`EntityNamespace::Relation`]; a function or procedure for
    /// [`EntityNamespace::Routine`]. Rejects a blank `qualified_name` —
    /// the same non-blank rule [`CrossReferenceGraph::record`] and
    /// [`Reference::new`] themselves enforce on a qualified name.
    /// Idempotent: registering the same name in the same namespace twice
    /// has no additional effect. The two namespaces are independent
    /// registries (module docs above): the same qualified name may be
    /// registered in both, as real PostgreSQL permits.
    pub fn register_entity(
        &mut self,
        namespace: EntityNamespace,
        qualified_name: impl Into<String>,
    ) -> Result<(), CrossReferenceError> {
        let qualified_name = qualified_name.into();
        if is_blank(&qualified_name) {
            return Err(CrossReferenceError::BlankEntityName);
        }
        self.known_set_mut(namespace).insert(qualified_name);
        Ok(())
    }

    /// `true` when `qualified_name` was registered in `namespace`
    /// ([`CrossReferenceGraph::register_entity`]).
    pub fn is_known(&self, namespace: EntityNamespace, qualified_name: &str) -> bool {
        self.known_set(namespace).contains(qualified_name)
    }

    /// Records that the entity named `source` carries a pointer of kind
    /// `kind` at `target_qualified_name`. Rejects a blank `source` or
    /// `target_qualified_name` — the same non-blank rule
    /// [`Reference::new`] itself enforces on a qualified name. Never
    /// resolves `external` here (module docs above); call one of the
    /// query methods for the resolved view.
    ///
    /// Does not deduplicate: recording the identical `(source, kind,
    /// target_qualified_name)` edge twice stores it twice, and every
    /// accessor then returns it twice — a deliberate choice, faithful to
    /// whatever was recorded, not a defect. A caller that must not record
    /// the same catalog row more than once (e.g. the import orchestration
    /// service of `specs/reverse-engineering/tasks.md` task 7) is
    /// responsible for not calling `record` twice for it.
    pub fn record(
        &mut self,
        source: impl Into<String>,
        kind: CrossReferenceKind,
        target_qualified_name: impl Into<String>,
    ) -> Result<(), CrossReferenceError> {
        let source = source.into();
        if is_blank(&source) {
            return Err(CrossReferenceError::BlankSource);
        }
        let target_qualified_name = target_qualified_name.into();
        if is_blank(&target_qualified_name) {
            return Err(CrossReferenceError::BlankTarget);
        }
        self.edges.push(CrossReferenceRecord {
            source,
            kind,
            target_qualified_name,
        });
        Ok(())
    }

    /// "What does `source_qualified_name` reference": every edge
    /// recorded with that source, resolved, in recording order. Empty
    /// when nothing was ever recorded for it.
    pub fn references_from(&self, source_qualified_name: &str) -> Vec<ResolvedReference> {
        self.edges
            .iter()
            .filter(|record| record.source == source_qualified_name)
            .map(|record| self.resolve(record))
            .collect()
    }

    /// "What references `target_qualified_name`": every edge recorded
    /// with that target, resolved, in recording order. Empty when
    /// nothing ever pointed at it.
    pub fn references_to(&self, target_qualified_name: &str) -> Vec<ResolvedReference> {
        self.edges
            .iter()
            .filter(|record| record.target_qualified_name == target_qualified_name)
            .map(|record| self.resolve(record))
            .collect()
    }

    /// Every recorded edge whose target is not a registered entity —
    /// spec.md's Entity extraction exception, in recording order.
    pub fn external_reference_notices(&self) -> Vec<ExternalReferenceNotice> {
        self.edges
            .iter()
            .filter(|record| {
                !self
                    .known_set(record.kind.target_namespace())
                    .contains(&record.target_qualified_name)
            })
            .map(|record| ExternalReferenceNotice {
                source: record.source.clone(),
                kind: record.kind,
                target_qualified_name: record.target_qualified_name.clone(),
            })
            .collect()
    }

    /// Resolves one record against the current known-entity registry, in
    /// the namespace `record.kind` targets (module docs above).
    fn resolve(&self, record: &CrossReferenceRecord) -> ResolvedReference {
        let namespace = record.kind.target_namespace();
        let external = !self
            .known_set(namespace)
            .contains(&record.target_qualified_name);
        let target = Reference::new(record.target_qualified_name.clone(), external)
            // Never fails: `record` already rejected a blank
            // `target_qualified_name` before it was stored.
            .expect("target qualified name was already validated non-blank by record()");
        ResolvedReference {
            source: record.source.clone(),
            kind: record.kind,
            target,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_graph_knows_nothing() {
        let graph = CrossReferenceGraph::new();
        assert!(!graph.is_known(EntityNamespace::Relation, "sales.orders"));
        assert!(graph.references_from("sales.orders").is_empty());
        assert!(graph.references_to("sales.orders").is_empty());
        assert!(graph.external_reference_notices().is_empty());
    }

    #[test]
    fn default_graph_behaves_like_a_new_one() {
        let graph = CrossReferenceGraph::default();
        assert!(!graph.is_known(EntityNamespace::Relation, "sales.orders"));
        assert!(graph.references_from("sales.orders").is_empty());
    }

    #[test]
    fn register_entity_makes_is_known_true() {
        let mut graph = CrossReferenceGraph::new();
        graph
            .register_entity(EntityNamespace::Relation, "sales.orders")
            .unwrap();
        assert!(graph.is_known(EntityNamespace::Relation, "sales.orders"));
        assert!(!graph.is_known(EntityNamespace::Relation, "sales.customers"));
    }

    #[test]
    fn register_entity_is_idempotent() {
        let mut graph = CrossReferenceGraph::new();
        graph
            .register_entity(EntityNamespace::Relation, "sales.orders")
            .unwrap();
        graph
            .register_entity(EntityNamespace::Relation, "sales.orders")
            .unwrap();
        assert!(graph.is_known(EntityNamespace::Relation, "sales.orders"));
    }

    #[test]
    fn resolves_an_internal_reference_when_the_target_is_known() {
        let mut graph = CrossReferenceGraph::new();
        graph
            .register_entity(EntityNamespace::Relation, "hr.employees")
            .unwrap();
        graph
            .record(
                "hr.departments",
                CrossReferenceKind::ForeignKey,
                "hr.employees",
            )
            .unwrap();

        let refs = graph.references_from("hr.departments");
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].source(), "hr.departments");
        assert_eq!(refs[0].kind(), CrossReferenceKind::ForeignKey);
        assert_eq!(refs[0].target().qualified_name(), "hr.employees");
        assert!(!refs[0].target().external());
    }

    #[test]
    fn resolves_an_external_reference_when_the_target_is_not_known() {
        let mut graph = CrossReferenceGraph::new();
        graph
            .record(
                "sales.orders",
                CrossReferenceKind::ForeignKey,
                "other_app.legacy_customers",
            )
            .unwrap();

        let refs = graph.references_from("sales.orders");
        assert_eq!(refs.len(), 1);
        assert!(refs[0].target().external());
        assert_eq!(
            refs[0].target().qualified_name(),
            "other_app.legacy_customers"
        );
    }

    #[test]
    fn resolution_is_independent_of_recording_versus_registration_order() {
        let mut graph = CrossReferenceGraph::new();
        // Edge recorded before its target is registered.
        graph
            .record(
                "sales.orders",
                CrossReferenceKind::ForeignKey,
                "sales.customers",
            )
            .unwrap();
        graph
            .register_entity(EntityNamespace::Relation, "sales.customers")
            .unwrap();

        let refs = graph.references_from("sales.orders");
        assert!(!refs[0].target().external());
    }

    #[test]
    fn references_from_returns_every_outgoing_edge_in_recorded_order() {
        let mut graph = CrossReferenceGraph::new();
        graph
            .record(
                "sales.orders",
                CrossReferenceKind::ForeignKey,
                "sales.customers",
            )
            .unwrap();
        graph
            .record(
                "sales.orders",
                CrossReferenceKind::TriggerFunction,
                "audit.log_change",
            )
            .unwrap();

        let refs = graph.references_from("sales.orders");
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].kind(), CrossReferenceKind::ForeignKey);
        assert_eq!(refs[0].target().qualified_name(), "sales.customers");
        assert_eq!(refs[1].kind(), CrossReferenceKind::TriggerFunction);
        assert_eq!(refs[1].target().qualified_name(), "audit.log_change");
    }

    #[test]
    fn references_from_is_empty_for_a_source_with_no_recorded_edges() {
        let mut graph = CrossReferenceGraph::new();
        graph
            .record(
                "sales.orders",
                CrossReferenceKind::ForeignKey,
                "sales.customers",
            )
            .unwrap();
        assert!(graph.references_from("sales.customers").is_empty());
    }

    #[test]
    fn references_to_returns_every_incoming_edge_pointing_at_a_target() {
        let mut graph = CrossReferenceGraph::new();
        // TriggerFunction targets the routine namespace (module docs
        // above): audit.log_change is a function here, not a relation.
        graph
            .register_entity(EntityNamespace::Routine, "audit.log_change")
            .unwrap();
        graph
            .record(
                "sales.customers",
                CrossReferenceKind::TriggerFunction,
                "audit.log_change",
            )
            .unwrap();
        graph
            .record(
                "inventory.stock",
                CrossReferenceKind::TriggerFunction,
                "audit.log_change",
            )
            .unwrap();

        let refs = graph.references_to("audit.log_change");
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].source(), "sales.customers");
        assert_eq!(refs[1].source(), "inventory.stock");
        assert!(!refs[0].target().external());
        assert!(!refs[1].target().external());
    }

    #[test]
    fn references_to_is_empty_for_a_target_nobody_references() {
        let graph = CrossReferenceGraph::new();
        assert!(graph.references_to("sales.orders").is_empty());
    }

    #[test]
    fn trigger_function_and_relation_kinds_resolve_against_separate_namespace_registrations() {
        let mut graph = CrossReferenceGraph::new();
        // Register only the routine first — real PostgreSQL lets a
        // relation and a routine share the identical qualified name
        // (confirmed live: `CREATE TABLE x.widget` and `CREATE FUNCTION
        // x.widget()` coexist in the same schema without conflict).
        graph
            .register_entity(EntityNamespace::Routine, "app.widget")
            .unwrap();
        graph
            .record(
                "app.widget_trg",
                CrossReferenceKind::TriggerFunction,
                "app.widget",
            )
            .unwrap();
        graph
            .record("app.orders", CrossReferenceKind::ForeignKey, "app.widget")
            .unwrap();

        // The TriggerFunction edge resolves internal against the routine
        // registration...
        assert!(
            !graph.references_from("app.widget_trg")[0]
                .target()
                .external()
        );
        // ...but the ForeignKey edge — a relation-kind pointer — must not
        // be fooled by the same-named routine registration into
        // resolving internal too.
        assert!(graph.references_from("app.orders")[0].target().external());

        // Now register the relation under the identical name too — the
        // full collision.
        graph
            .register_entity(EntityNamespace::Relation, "app.widget")
            .unwrap();

        // The ForeignKey edge now resolves internal, against the
        // relation registration...
        assert!(!graph.references_from("app.orders")[0].target().external());
        // ...and the TriggerFunction edge still resolves internal
        // against the routine registration, unaffected by the relation
        // registration that now also shares its name.
        assert!(
            !graph.references_from("app.widget_trg")[0]
                .target()
                .external()
        );
    }

    #[test]
    fn covers_partition_parent_and_sequence_owned_by_kinds() {
        let mut graph = CrossReferenceGraph::new();
        graph
            .register_entity(EntityNamespace::Relation, "sales.orders")
            .unwrap();
        graph
            .record(
                "sales.orders_2024",
                CrossReferenceKind::PartitionParent,
                "sales.orders",
            )
            .unwrap();
        graph
            .record(
                "sales.invoice_number_seq",
                CrossReferenceKind::SequenceOwnedBy,
                "sales.orders.order_id",
            )
            .unwrap();

        assert_eq!(
            graph.references_from("sales.orders_2024")[0].kind(),
            CrossReferenceKind::PartitionParent
        );
        let sequence_owned_by = &graph.references_from("sales.invoice_number_seq")[0];
        assert_eq!(
            sequence_owned_by.target().qualified_name(),
            "sales.orders.order_id"
        );
        // "sales.orders.order_id" was never itself registered — only
        // "sales.orders" was — so this proves resolution checks the
        // target's own qualified-name membership (module docs above:
        // qualified-name membership, not schema-name membership), not
        // merely that the target shares a schema with something known,
        // and exercises SequenceOwnedBy's column-level target end to
        // end.
        assert!(sequence_owned_by.target().external());
    }

    #[test]
    fn covers_constraint_trigger_table_and_view_dependency_kinds() {
        let mut graph = CrossReferenceGraph::new();
        graph
            .record(
                "sales.orders_audit_trg",
                CrossReferenceKind::ConstraintTriggerTable,
                "sales.orders_history",
            )
            .unwrap();
        graph
            .record(
                "sales.v_customer_revenue",
                CrossReferenceKind::ViewDependency,
                "sales.customers",
            )
            .unwrap();

        assert_eq!(
            graph.references_from("sales.orders_audit_trg")[0].kind(),
            CrossReferenceKind::ConstraintTriggerTable
        );
        assert_eq!(
            graph.references_from("sales.v_customer_revenue")[0].kind(),
            CrossReferenceKind::ViewDependency
        );
    }

    #[test]
    fn external_reference_notices_lists_only_unresolved_edges() {
        let mut graph = CrossReferenceGraph::new();
        graph
            .register_entity(EntityNamespace::Relation, "hr.employees")
            .unwrap();
        graph
            .record(
                "hr.departments",
                CrossReferenceKind::ForeignKey,
                "hr.employees",
            )
            .unwrap();
        graph
            .record(
                "sales.customers",
                CrossReferenceKind::TriggerFunction,
                "other_app.audit_fn",
            )
            .unwrap();

        let notices = graph.external_reference_notices();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].source(), "sales.customers");
        assert_eq!(notices[0].kind(), CrossReferenceKind::TriggerFunction);
        assert_eq!(notices[0].target_qualified_name(), "other_app.audit_fn");
    }

    #[test]
    fn external_reference_notices_is_empty_when_every_target_is_known() {
        let mut graph = CrossReferenceGraph::new();
        graph
            .register_entity(EntityNamespace::Relation, "hr.employees")
            .unwrap();
        graph
            .record(
                "hr.departments",
                CrossReferenceKind::ForeignKey,
                "hr.employees",
            )
            .unwrap();
        assert!(graph.external_reference_notices().is_empty());
    }

    #[test]
    fn record_rejects_a_blank_source() {
        let mut graph = CrossReferenceGraph::new();
        assert_eq!(
            graph.record("", CrossReferenceKind::ForeignKey, "hr.employees"),
            Err(CrossReferenceError::BlankSource)
        );
    }

    #[test]
    fn record_rejects_a_whitespace_only_source() {
        let mut graph = CrossReferenceGraph::new();
        assert_eq!(
            graph.record("   ", CrossReferenceKind::ForeignKey, "hr.employees"),
            Err(CrossReferenceError::BlankSource)
        );
    }

    #[test]
    fn record_rejects_a_blank_target() {
        let mut graph = CrossReferenceGraph::new();
        assert_eq!(
            graph.record("hr.departments", CrossReferenceKind::ForeignKey, ""),
            Err(CrossReferenceError::BlankTarget)
        );
    }

    #[test]
    fn record_rejects_a_whitespace_only_target() {
        let mut graph = CrossReferenceGraph::new();
        assert_eq!(
            graph.record("hr.departments", CrossReferenceKind::ForeignKey, "   "),
            Err(CrossReferenceError::BlankTarget)
        );
    }

    #[test]
    fn a_rejected_record_call_leaves_the_graph_unchanged() {
        let mut graph = CrossReferenceGraph::new();
        let _ = graph.record("", CrossReferenceKind::ForeignKey, "hr.employees");
        assert!(graph.references_to("hr.employees").is_empty());
    }

    #[test]
    fn register_entity_rejects_a_blank_qualified_name() {
        let mut graph = CrossReferenceGraph::new();
        assert_eq!(
            graph.register_entity(EntityNamespace::Relation, ""),
            Err(CrossReferenceError::BlankEntityName)
        );
    }

    #[test]
    fn register_entity_rejects_a_whitespace_only_qualified_name() {
        let mut graph = CrossReferenceGraph::new();
        assert_eq!(
            graph.register_entity(EntityNamespace::Relation, "   "),
            Err(CrossReferenceError::BlankEntityName)
        );
    }

    #[test]
    fn a_rejected_register_entity_call_leaves_the_graph_unchanged() {
        let mut graph = CrossReferenceGraph::new();
        let _ = graph.register_entity(EntityNamespace::Relation, "");
        assert!(!graph.is_known(EntityNamespace::Relation, ""));
    }
}
