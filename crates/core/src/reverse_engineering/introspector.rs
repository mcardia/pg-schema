//! The [`Introspector`] port: reads an existing PostgreSQL database's
//! `pg_catalog` (ADR-008) and reports back the entities it finds, per
//! selected schema, with granular progress and degraded-path warnings
//! along the way — the extraction half of plan.md's "selection →
//! extraction → assembly → atomic commit" pipeline (the other three
//! steps are `specs/reverse-engineering/tasks.md` task 7). No
//! implementation exists in this crate: `crates/adapter-pg` implements
//! this port against real `tokio-postgres` connections (tasks 9-16);
//! this crate ships only the contract and a `FakeIntrospector` test
//! double (`super::fakes`) for task 7's orchestration-service tests.
//!
//! ## Fire-and-forget, like `DbGateway`
//!
//! Every operation follows `crate::ports::db_gateway`'s established
//! shape (ADR-006: the domain core stays sync; the real work runs on the
//! adapter's own background tokio runtime): it returns immediately with
//! a `Box<dyn CancellationHandle>` — the same trait `DbGateway` already
//! defines, reused as-is rather than duplicated, since its "best-effort,
//! idempotent cancel" contract is exactly what this port needs too — and
//! delivers its result(s) later through caller-supplied callbacks.
//! [`Introspector::extract`], unlike any `DbGateway` operation, is
//! long-running enough to need more than one callback:
//! [`ExtractionCallbacks::on_progress`] and
//! [`ExtractionCallbacks::on_warning`] may each fire any number of times
//! over the operation's lifetime, before exactly one final call to
//! [`ExtractionCallbacks::on_complete`].
//!
//! ## Phases: one per top-level entity array, not one per catalog query
//!
//! [`ExtractionPhase`] has exactly the nine variants
//! `docs/reference/model-files.md`'s Per-schema model file section lists
//! as top-level arrays — `sequences`, `enumTypes`, `domainTypes`,
//! `compositeTypes`, `tables`, `views`, `materializedViews`,
//! `functions`, `procedures` — deliberately excluding `extensions` (that
//! document's own words: "database-scoped, not schema-scoped ... belong
//! to the manifest instead", owned by `specs/project-save-load/` task
//! 1's manifest, not this per-schema extraction — the same exclusion
//! `crate::model`'s own docs already apply) and excluding a schema's own
//! `id`/`name`/`comment` (identity is task 8's job; `name`/`comment` are
//! carried on [`ExtractedSchema`] directly, below). Constraints,
//! indexes, triggers, and RLS policies never get a phase of their own:
//! model-files.md nests every one of them under a `Table`, so they
//! arrive already assembled inside each element of
//! [`ExtractionPhase::Tables`]'s `Vec<`[`crate::model::Table`]`>`, not as
//! a separate extraction step.
//!
//! This also settles what spec.md's "granular progress (per phase and
//! object type)" means at this port's level: ADR-008 commits to "few
//! set-based queries" — one query per entity kind, across every selected
//! schema at once, not one query per schema — so "phase" and "object
//! type" name the same axis here, not two independent ones. A caller
//! wanting per-schema granularity gets it for free once `on_complete`
//! delivers [`ExtractionOutcome`]'s per-schema [`ExtractedSchema`]
//! entries; there is no intermediate per-schema progress event, since a
//! single phase's query does not resolve schema-by-schema in the first
//! place.
//!
//! `specs/project-save-load/tasks.md` task 3 adds [`Extension`] to
//! [`ExtractionOutcome`] as a flat, database-scoped field — not a tenth
//! [`ExtractionPhase`] variant. The reasoning above for excluding
//! extensions from that enum still holds unchanged: `ExtractionPhase`
//! names top-level *per-schema model file* arrays, and extensions are not
//! one (model-files.md's own words, quoted below). `ExtractionOutcome`
//! itself is a different, whole-operation-scoped type with no such
//! constraint, so it carries `extensions` alongside `schemas` with no
//! progress event of its own, fetched once per whole database rather than
//! once per selected schema (`crates/adapter-pg`'s own
//! `introspection::extensions` module fixes exactly how).
//!
//! ## Warnings vs. the model's own external-reference notices
//!
//! [`ImportWarning`] is `core`'s port-level type designed for
//! object-level degradation reporting: one entry per object skipped for
//! lack of privilege, or because a transient catalog-query error was
//! retried once and still failed. It is not, in practice, what satisfies
//! spec.md's Degraded-path handling functional requirement today: per
//! `adapter-pg`'s own module doc
//! (`crates/adapter-pg/src/introspection.rs:179`), that requirement is
//! met by a uniform whole-operation abort — the same disposition as
//! connection loss — not by per-object warnings. It is a distinct
//! concept from [`crate::model::ExternalReferenceNotice`] (task 5): a
//! warning means data is *missing* from the model (an object this
//! session could not read at all); an external-reference notice means
//! every object *is* present — one of them just points outside the
//! selected schemas, informational, nothing lost. Producing
//! external-reference notices needs a fully assembled
//! [`crate::model::CrossReferenceGraph`] over everything a selection
//! extracted, which only exists once task 7's assembly step has
//! registered every [`ExtractedSchema`]'s entities into one — so this
//! port never produces one itself; `extract`'s own outcome carries
//! [`ImportWarning`]s only.

use crate::model::{
    CompositeType, DomainType, EnumType, Extension, Function, MaterializedView, ObjectName,
    Procedure, Sequence, Table, View,
};
use crate::ports::{CancellationHandle, DbSession};
use thiserror::Error;

/// Which top-level entity array (`docs/reference/model-files.md`'s
/// Per-schema model file section) an [`ExtractionProgress`] event or
/// [`ImportWarning`] concerns — see this module's docs for why this list
/// has exactly these nine variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExtractionPhase {
    Sequences,
    EnumTypes,
    DomainTypes,
    CompositeTypes,
    Tables,
    Views,
    MaterializedViews,
    Functions,
    Procedures,
}

/// One progress event [`Introspector::extract`]'s
/// [`ExtractionCallbacks::on_progress`] may fire, any number of times,
/// before [`ExtractionCallbacks::on_complete`] (module docs above:
/// "phase" and "object type" name the same axis at this port's level).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtractionProgress {
    /// `phase`'s set-based catalog query has started.
    PhaseStarted(ExtractionPhase),
    /// `phase`'s catalog query returned; `object_count` is how many
    /// objects of that kind were found across every selected schema
    /// combined.
    PhaseCompleted {
        phase: ExtractionPhase,
        object_count: usize,
    },
}

/// `core`'s port-level type for object-level degradation reporting: one
/// entry per object [`Introspector::extract`] could not read, with
/// enough context to report it (module docs above: distinct from
/// [`crate::model::ExternalReferenceNotice`], and not, in practice, what
/// currently satisfies spec.md's Degraded-path handling functional
/// requirement — see the module docs above).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportWarning {
    /// The general case, at this port's level, of an object this session
    /// could not read for lack of privilege on the `pg_catalog` relation
    /// backing it. `core` defines this variant for that general case;
    /// whether any given `Introspector` implementation can actually
    /// construct one depends on the adapter. Per `adapter-pg`'s own
    /// module doc (`crates/adapter-pg/src/introspection.rs:179`,
    /// "Degraded paths: retried once, then a uniform whole-operation
    /// abort"), no `Introspector` implementation in this crate today has
    /// a reachable path to construct one outside tests.
    PrivilegeDenied {
        phase: ExtractionPhase,
        qualified_name: String,
    },
    /// A transient catalog-query error for this object was retried once
    /// (spec's exception: "Transient errors on individual catalog
    /// queries: retried once before being treated as a skip or abort")
    /// and the retry also failed, so the object was skipped rather than
    /// aborting the whole import.
    TransientRetryExhausted {
        phase: ExtractionPhase,
        qualified_name: String,
    },
}

impl ImportWarning {
    /// Which phase the skipped object belonged to.
    pub fn phase(&self) -> ExtractionPhase {
        match self {
            ImportWarning::PrivilegeDenied { phase, .. }
            | ImportWarning::TransientRetryExhausted { phase, .. } => *phase,
        }
    }

    /// The skipped object's own qualified name, as far as it could be
    /// determined without the privilege (or the working query) to read
    /// it.
    pub fn qualified_name(&self) -> &str {
        match self {
            ImportWarning::PrivilegeDenied { qualified_name, .. }
            | ImportWarning::TransientRetryExhausted { qualified_name, .. } => qualified_name,
        }
    }
}

/// A whole-operation failure of [`Introspector::discover_schemas`] or
/// [`Introspector::extract`] — distinct from [`ImportWarning`], which
/// covers a single skipped object without failing the operation as a
/// whole. Adapter-agnostic by design, like
/// [`crate::connection::ConnectionFailure`]: no adapter source-error
/// payload, so `core` never depends on adapter error types
/// (docs/standards/TESTING.md pure-core guard).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum IntrospectionFailure {
    /// The connection was lost mid-operation (spec: "a connection lost
    /// mid-import ... aborts with a clear message and no
    /// corrupt/half-populated model").
    #[error("connection lost during introspection")]
    ConnectionLost,
}

/// One selected schema's fully extracted entities — every top-level
/// array `docs/reference/model-files.md`'s Per-schema model file section
/// defines except `formatVersion` and `id` (assigned by task 7's
/// assembly step over task 8's merge/identity rules, not by extraction).
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedSchema {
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

impl ExtractedSchema {
    // Flat record, no cross-field relationship to group away —
    // `Table::new`'s `#[allow]` comment (`model/table.rs`) states the
    // general policy this follows: every field here is independently
    // required (possibly empty), not a mutually exclusive or
    // conditional pair.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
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

    /// The database schema name (`docs/reference/model-files.md`'s
    /// per-schema `name` field).
    pub fn name(&self) -> &ObjectName {
        &self.name
    }

    /// `COMMENT ON SCHEMA`, or `None` if none.
    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }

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

/// The success payload of [`Introspector::extract`]: every selected
/// schema's extracted entities, in the order the selection was given,
/// plus every extension the source database had installed at import time
/// (module docs above: "Phases: one per top-level entity array" —
/// `extensions` is a flat, whole-database field, not grouped per schema
/// and not tracked by any [`ExtractionPhase`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ExtractionOutcome {
    schemas: Vec<ExtractedSchema>,
    extensions: Vec<Extension>,
}

impl ExtractionOutcome {
    /// Builds an outcome from `schemas` alone, `extensions` defaulting to
    /// empty — kept a single-argument constructor so every existing call
    /// site across this crate (many `ExtractionOutcome::new(vec![...])`
    /// tests predate `extensions`) keeps compiling unchanged; a caller
    /// that has extensions to report attaches them via
    /// [`ExtractionOutcome::with_extensions`], mirroring
    /// [`crate::model::Reference::with_external`]'s own narrow,
    /// purpose-built setter style (this codebase's immutable-value-type
    /// convention).
    pub fn new(schemas: Vec<ExtractedSchema>) -> Self {
        Self {
            schemas,
            extensions: Vec::new(),
        }
    }

    /// Returns a copy of this outcome with `extensions` replaced,
    /// `schemas` unchanged.
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Self {
        self.extensions = extensions;
        self
    }

    pub fn schemas(&self) -> &[ExtractedSchema] {
        &self.schemas
    }

    /// Every extension the source database had installed at import time
    /// (`docs/reference/model-files.md`'s Extension section), database-
    /// scoped — never grouped per schema. `installSchema`'s `external`
    /// flag is not yet corrected against the whole selection at this
    /// port's level (module docs above, and
    /// `super::orchestrator`'s own "Assembly" docs: only assembly can tell
    /// "selected" apart from "actually assembled").
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }
}

/// The completion callback [`Introspector::discover_schemas`] invokes
/// with its outcome — every non-system schema visible to the connected
/// role (spec: "list non-system schemas for selection"), or an
/// [`IntrospectionFailure`]. An empty `Ok` list is itself the "zero
/// visible schemas" exception spec.md documents under Schema discovery
/// and selection ("insufficient privileges: clear message, import
/// blocked") — this port surfaces the fact plainly; deciding it warrants
/// a blocking message is the caller's concern, not a distinct failure
/// variant here.
pub type SchemaDiscoveryCallback =
    Box<dyn FnOnce(Result<Vec<ObjectName>, IntrospectionFailure>) + Send>;

/// The callback [`Introspector::extract`] invokes, any number of times,
/// to report [`ExtractionProgress`].
pub type ExtractionProgressCallback = Box<dyn Fn(ExtractionProgress) + Send>;

/// The callback [`Introspector::extract`] invokes, any number of times,
/// to report an [`ImportWarning`] for one skipped object.
pub type ExtractionWarningCallback = Box<dyn Fn(ImportWarning) + Send>;

/// The completion callback [`Introspector::extract`] invokes exactly
/// once, after every [`ExtractionProgressCallback`]/
/// [`ExtractionWarningCallback`] call it is going to make, with the
/// operation's final [`ExtractionOutcome`] or an [`IntrospectionFailure`].
pub type ExtractionOutcomeCallback =
    Box<dyn FnOnce(Result<ExtractionOutcome, IntrospectionFailure>) + Send>;

/// The three callbacks one [`Introspector::extract`] call delivers
/// through, bundled together rather than three separate parameters
/// (module docs above: this operation, unlike any `DbGateway` one, needs
/// more than a single final callback).
pub struct ExtractionCallbacks {
    pub on_progress: ExtractionProgressCallback,
    pub on_warning: ExtractionWarningCallback,
    pub on_complete: ExtractionOutcomeCallback,
}

/// Reads an existing PostgreSQL database's `pg_catalog` (ADR-008) into
/// the ADR-007 domain model, per selected schema. See this module's docs
/// for the fire-and-forget shape both operations share with `DbGateway`,
/// and for how a concrete implementation is expected to recover a
/// queryable connection from the opaque `session` parameter.
pub trait Introspector: Send + Sync {
    /// Lists every non-system schema visible to the connected role, for
    /// the import's schema-selection step (spec: "On import start, list
    /// all non-system schemas ... all pre-selected"). Returns
    /// immediately with a handle to cancel the in-flight request; the
    /// outcome is delivered to `on_complete` per `DbGateway`'s
    /// cancellation contract (`crate::ports::db_gateway`'s module docs),
    /// reused unchanged here.
    fn discover_schemas(
        &self,
        session: &dyn DbSession,
        on_complete: SchemaDiscoveryCallback,
    ) -> Box<dyn CancellationHandle>;

    /// Extracts every entity in `schemas` from `session`'s connected
    /// database, streaming granular progress and degraded-path warnings
    /// through `callbacks` as the operation proceeds, and delivering the
    /// final outcome to `callbacks.on_complete` exactly once. Returns
    /// immediately with a handle to cancel the in-flight operation, per
    /// the same best-effort cancellation contract `DbGateway` defines: a
    /// cancelled operation may still deliver some or all of its
    /// callbacks if they had already fired or were already in flight
    /// when `cancel()` was called, and may otherwise stop delivering any
    /// further ones.
    fn extract(
        &self,
        session: &dyn DbSession,
        schemas: &[ObjectName],
        callbacks: ExtractionCallbacks,
    ) -> Box<dyn CancellationHandle>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::EntityId;

    fn enum_type(name: &str) -> EnumType {
        EnumType::new(
            EntityId::new(format!("enm_{name}")).unwrap(),
            ObjectName::new(name).unwrap(),
            vec!["a".to_string(), "b".to_string()],
            None,
        )
    }

    fn schema(name: &str, enum_types: Vec<EnumType>) -> ExtractedSchema {
        ExtractedSchema::new(
            ObjectName::new(name).unwrap(),
            Some("a schema comment".to_string()),
            vec![],
            enum_types,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        )
    }

    #[test]
    fn extracted_schema_exposes_its_name_and_comment() {
        let schema = schema("hr", vec![]);
        assert_eq!(schema.name().as_str(), "hr");
        assert_eq!(schema.comment(), Some("a schema comment"));
    }

    #[test]
    fn extracted_schema_with_no_comment_exposes_none() {
        let schema = ExtractedSchema::new(
            ObjectName::new("hr").unwrap(),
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
    fn extracted_schema_exposes_the_entity_arrays_it_was_given() {
        let schema = schema("hr", vec![enum_type("employee_role")]);
        assert_eq!(schema.enum_types().len(), 1);
        assert_eq!(schema.enum_types()[0].name().as_str(), "employee_role");
        assert!(schema.sequences().is_empty());
        assert!(schema.domain_types().is_empty());
        assert!(schema.composite_types().is_empty());
        assert!(schema.tables().is_empty());
        assert!(schema.views().is_empty());
        assert!(schema.materialized_views().is_empty());
        assert!(schema.functions().is_empty());
        assert!(schema.procedures().is_empty());
    }

    #[test]
    fn a_default_extraction_outcome_has_no_schemas() {
        assert!(ExtractionOutcome::default().schemas().is_empty());
    }

    #[test]
    fn a_freshly_built_extraction_outcome_has_no_extensions() {
        assert!(ExtractionOutcome::new(vec![]).extensions().is_empty());
    }

    #[test]
    fn with_extensions_attaches_extensions_and_leaves_schemas_unchanged() {
        let extension = Extension::new(
            EntityId::new("ext_citext").unwrap(),
            ObjectName::new("citext").unwrap(),
            crate::model::ExtensionVersion::new("1.6").unwrap(),
            true,
            crate::model::Reference::new("public", true).unwrap(),
            None,
        );
        let outcome =
            ExtractionOutcome::new(vec![schema("hr", vec![])]).with_extensions(vec![extension]);

        assert_eq!(outcome.schemas().len(), 1);
        assert_eq!(outcome.extensions().len(), 1);
        assert_eq!(outcome.extensions()[0].name().as_str(), "citext");
    }

    #[test]
    fn extraction_outcome_exposes_its_schemas_in_order() {
        let outcome = ExtractionOutcome::new(vec![schema("hr", vec![]), schema("sales", vec![])]);
        let names: Vec<&str> = outcome
            .schemas()
            .iter()
            .map(|s| s.name().as_str())
            .collect();
        assert_eq!(names, vec!["hr", "sales"]);
    }

    #[test]
    fn extraction_progress_phase_started_carries_its_phase() {
        let event = ExtractionProgress::PhaseStarted(ExtractionPhase::Tables);
        assert_eq!(
            event,
            ExtractionProgress::PhaseStarted(ExtractionPhase::Tables)
        );
        assert_ne!(
            event,
            ExtractionProgress::PhaseStarted(ExtractionPhase::Views)
        );
    }

    #[test]
    fn extraction_progress_phase_completed_carries_phase_and_object_count() {
        let event = ExtractionProgress::PhaseCompleted {
            phase: ExtractionPhase::Tables,
            object_count: 42,
        };
        assert_eq!(
            event,
            ExtractionProgress::PhaseCompleted {
                phase: ExtractionPhase::Tables,
                object_count: 42,
            }
        );
    }

    #[test]
    fn import_warning_privilege_denied_exposes_phase_and_qualified_name() {
        let warning = ImportWarning::PrivilegeDenied {
            phase: ExtractionPhase::Tables,
            qualified_name: "sales.secret_ledger".to_string(),
        };
        assert_eq!(warning.phase(), ExtractionPhase::Tables);
        assert_eq!(warning.qualified_name(), "sales.secret_ledger");
    }

    #[test]
    fn import_warning_transient_retry_exhausted_exposes_phase_and_qualified_name() {
        let warning = ImportWarning::TransientRetryExhausted {
            phase: ExtractionPhase::Views,
            qualified_name: "sales.v_flaky".to_string(),
        };
        assert_eq!(warning.phase(), ExtractionPhase::Views);
        assert_eq!(warning.qualified_name(), "sales.v_flaky");
    }

    #[test]
    fn the_two_import_warning_variants_are_distinguishable() {
        let denied = ImportWarning::PrivilegeDenied {
            phase: ExtractionPhase::Tables,
            qualified_name: "sales.secret_ledger".to_string(),
        };
        let retried = ImportWarning::TransientRetryExhausted {
            phase: ExtractionPhase::Tables,
            qualified_name: "sales.secret_ledger".to_string(),
        };
        assert_ne!(denied, retried);
    }

    #[test]
    fn connection_lost_is_a_bare_variant_with_a_display_message() {
        assert_eq!(
            IntrospectionFailure::ConnectionLost,
            IntrospectionFailure::ConnectionLost
        );
        assert!(!IntrospectionFailure::ConnectionLost.to_string().is_empty());
    }

    #[test]
    fn extraction_phases_are_pairwise_distinct() {
        let phases = [
            ExtractionPhase::Sequences,
            ExtractionPhase::EnumTypes,
            ExtractionPhase::DomainTypes,
            ExtractionPhase::CompositeTypes,
            ExtractionPhase::Tables,
            ExtractionPhase::Views,
            ExtractionPhase::MaterializedViews,
            ExtractionPhase::Functions,
            ExtractionPhase::Procedures,
        ];
        for (i, a) in phases.iter().enumerate() {
            for (j, b) in phases.iter().enumerate() {
                assert_eq!(
                    i == j,
                    a == b,
                    "phases at {i} and {j} should differ unless equal"
                );
            }
        }
    }
}
