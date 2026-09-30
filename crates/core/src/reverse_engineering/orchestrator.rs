//! [`ImportOrchestrator`]: the import orchestration service — plan.md's
//! "selection → extraction → assembly → atomic commit" pipeline, the
//! three steps `introspector`'s own docs left to this task (6):
//! extraction is [`Introspector::extract`]; assembly and atomic commit are
//! this module's own [`ImportOrchestrator::import`].
//!
//! ## Selection is an input, not a pipeline step
//!
//! "Selection" here names the schema list the caller already decided on
//! (spec.md's acceptance criteria: "Given selected schemas, when the
//! import runs …"), not a step this service performs. Listing schemas for
//! the user to choose from is [`Introspector::discover_schemas`]'s job — a
//! separate, UI-facing concern spec.md's own Schema discovery and
//! selection functional requirement owns — and this service never calls
//! it: [`ImportOrchestrator::import`] takes the already-decided `schemas`
//! selection as a plain parameter, exactly as [`Introspector::extract`]
//! itself does.
//!
//! ## Assembly: one [`crate::model::CrossReferenceGraph`] over the whole
//! selection, folded back into every entity it touches
//!
//! [`crate::model::cross_reference`]'s own module docs name exactly what
//! this graph is for: "the runtime mechanism that resolves a
//! [`crate::model::Reference`]'s `external` flag against the entities an
//! import selection actually assembled" — i.e. it *computes* the
//! `external` value a `Reference` field ultimately carries, not merely a
//! side-channel list next to it. Every entity [`Introspector::extract`]
//! delivers already carries fully constructed `Reference` fields, but
//! their `external` bool cannot be correct yet at extraction time: a
//! single schema's own extraction has no way to know whether a
//! cross-schema target is really part of the whole selection, nor whether
//! a nominally-in-selection target was actually assembled at all (a
//! target this session genuinely could not read would simply be
//! missing here; [`super::ImportWarning::PrivilegeDenied`] exists for
//! that case, task 6, though its own docs show this is not a reachable
//! outcome of this crate's actual query design today) — only assembly,
//! once every schema's outcome is known, can tell "the target's schema
//! was selected" apart from "the
//! target itself has its own entry in what was actually assembled"
//! (model-files.md's `external` row: `false` only when the target "has
//! its own entry somewhere in this project"). This module therefore does
//! two things with the graph it builds, not one:
//!
//! - Computes [`crate::model::ExternalReferenceNotice`]s — spec.md's
//!   Entity extraction exception, emitted as the separate, informational
//!   list [`ImportOutcome::external_reference_notices`] exposes.
//! - Walks every assembled entity's own `Reference`-typed fields — a
//!   foreign key's `referenced_table`, a trigger's `function`/
//!   `constraint_table`, a table's `partitionOf` parent, a view's/
//!   materialized view's `dependencies`, a sequence's `ownedBy` —
//!   replacing each with a corrected copy carrying the graph's
//!   actually-resolved `external` value, before building the final
//!   [`crate::model::SchemaModel`].
//!
//! Neither [`crate::model::Reference`] nor any entity type this module
//! touches exposes a setter for that bool — this codebase's established
//! immutable-value-type style. [`crate::model::Reference::with_external`]
//! and this module's own narrow, purpose-built `corrected_*` transforms
//! (below), built from each type's public constructor and accessors, are
//! how a corrected copy is produced without adding one.
//!
//! ## Extension resolution: schema membership, not [`CrossReferenceGraph`]
//!
//! `specs/project-save-load/tasks.md` task 3 adds a third thing assembly
//! does with what extraction reported: [`Extension::install_schema`]'s
//! `external` flag is corrected too, but *not* through
//! [`CrossReferenceGraph`] — that graph only registers relations
//! ([`EntityNamespace::Relation`]) and functions ([`EntityNamespace::Routine`]),
//! never schemas themselves, so a schema-naming reference has nothing to
//! resolve against there. model-files.md's own rule is simpler than any
//! graph lookup needs to be: "`false` when that schema has its own entry
//! in `schemas` [the manifest's schema-file-entry array] ... `true` when
//! it does not" — and every element of the `schemas` selection this
//! service was given always ends up with its own [`ExtractedSchema`]
//! entry (module docs above: "Selection is an input"; even an empty
//! schema gets one). So [`resolve_extensions`] below checks each
//! extension's `install_schema` qualified name against the plain set of
//! extracted schema names — no edge recording, no namespace, just set
//! membership — which is both correct and simpler (KISS) than reusing
//! machinery built for a different kind of pointer.
//!
//! Every relation (table, view, materialized view, sequence) and function
//! the whole selection extracted is registered (procedures are not: a
//! trigger is bound to a function only, `pg_trigger.tgfoid`)
//! before any edge is recorded or any entity corrected, so resolution
//! never depends on visiting order across schemas —
//! [`crate::model::CrossReferenceGraph`]'s own docs guarantee
//! registration and recording are order-independent.
//!
//! ## Assembly: minting each [`crate::model::SchemaModel`]'s own `id`
//!
//! [`super::ExtractedSchema`] carries every top-level array
//! `docs/reference/model-files.md`'s Per-schema model file section
//! defines *except* the schema's own `id` — that module's own docs: "id
//! (assigned by task 7's assembly step over task 8's merge/identity
//! rules, not by extraction)." Task 8 (`specs/reverse-engineering/tasks.md`)
//! owns the real algorithm: OID-anchored where PostgreSQL provides one,
//! reconciled against whatever model a re-import already has on file. At
//! this task's scope, neither ingredient exists yet — no adapter
//! populates a schema's own catalog OID onto [`super::ExtractedSchema`]
//! (nothing in that type carries one), and no mechanism anywhere in this
//! crate yet loads "the model already on file" to reconcile against
//! (`specs/project-save-load/` owns that, and has not started). A
//! first-ever import — the only case this task can build against — has no
//! prior id to preserve in the first place. [`fresh_schema_id`] is this
//! task's own minimal, honestly-scoped answer: a name-derived id
//! (`sch_<name>`, the exact mnemonic convention model-files.md's own
//! worked examples already use, explicitly "not required … purely for
//! readability"), good enough to produce a complete, valid, saveable
//! ADR-007 model today. It is a **documented seam for task 8**, not a
//! merge algorithm of its own: task 8 supersedes this call outright once
//! it has an existing model and real catalog OIDs to reconcile against —
//! nothing in [`ImportOutcome`]'s own shape, or [`crate::model::SchemaModel`]'s
//! (whose `id` is a plain constructor input, never minted internally —
//! `schema_model`'s own docs), forecloses that.
//!
//! ## No aggregate-level model validation
//!
//! spec.md's Model handoff exception ("Model validation failure after
//! import … the previous model remains active") is not implemented here.
//! [`crate::model::SchemaModel`]'s own docs record why: every field
//! assembly places into it is already a pre-validated value type by
//! construction (`EntityId`, `ObjectName`, and every entity type's own
//! constructor, tasks 2-5) — there is no additional cross-cutting
//! invariant a freshly assembled, in-memory import could fail that Rust's
//! type system does not already rule out. This exception's real target —
//! a *loaded* file failing schema validation on read — belongs to
//! `specs/project-save-load/` once it owns loading, not to this
//! extraction-and-assembly pipeline.
//!
//! ## Atomic commit, precisely — grounded in ADR-003/ADR-006, no new
//! architecture
//!
//! spec.md's own exception: "Cancel during the final model-commit step:
//! the commit either completes atomically or rolls back — never a partial
//! model." There is no persistence layer at this task's scope
//! (`specs/project-save-load/` owns durable storage; nothing in `core`
//! yet holds "the current model" for an import to replace — the
//! `crate::workspace_state` placeholder is explicit that its own
//! reverse-engineering integration is a separate, later concern this
//! task's own line does not name). "Commit," here, can only mean what
//! this pure, in-memory core service can promise about the *value* it
//! hands back — precisely ADR-003's pure-core shape plus ADR-006's
//! fire-and-forget port contract, applied to one more layer, not a new
//! architectural idea:
//!
//! - Assembly ([`assemble`]) is one synchronous, side-effect-free
//!   function: it reads an already-complete [`super::ExtractionOutcome`]
//!   and returns a fully-formed [`ImportOutcome`] — there is no
//!   intermediate, partially-built value this module ever exposes to a
//!   caller, no incremental write a cancel could catch mid-flight.
//! - [`ImportOrchestrator::import`]'s completion callback is invoked
//!   **at most once**, and only ever with the complete result: extraction's
//!   own failure (propagated unchanged, before assembly ever runs), or the
//!   fully assembled [`ImportOutcome`] — never anything in between.
//! - Cancellation follows `crate::ports::db_gateway`'s already-established
//!   best-effort contract verbatim (reused, not reinvented):
//!   [`ImportOrchestrator::import`] returns a
//!   [`crate::ports::CancellationHandle`] whose `cancel()` both flags this
//!   module's own completion callback to skip delivery and forwards to
//!   the underlying extraction's own handle, so a cancel requested before
//!   extraction finishes suppresses this module's own outcome the same
//!   way any `DbGateway`/`Introspector` operation's cancel may suppress
//!   its callback — "may still fire… may never fire," never a partial
//!   value either way. A later, genuinely concurrent adapter could still
//!   race a late extraction outcome past a cancel request before this
//!   module notices; that race is exactly the one
//!   `crate::session`'s own docs already flag as reproducible only
//!   against a real adapter, not this crate's synchronous fakes — the
//!   defensive check here exists for that race, is not independently
//!   provable against [`super::fakes::FakeIntrospector`], and is
//!   documented as such rather than silently assumed sufficient.
//!
//! "Any pre-existing model is left untouched" (spec.md) holds vacuously at
//! this layer: [`ImportOrchestrator::import`] never reads or references
//! any prior model at all — it has no parameter for one — so cancelling
//! it, at any point, cannot disturb whatever a caller's own state (a
//! later feature's workspace/project store) may already hold.

use crate::model::{
    Constraint, ConstraintKind, ConstraintTriggerDetails, CrossReferenceGraph, CrossReferenceKind,
    Deferrability, EntityId, EntityNamespace, Extension, ExternalReferenceNotice, MaterializedView,
    ObjectName, PartitionMembership, Reference, SchemaModel, Sequence, Table, Trigger, View,
};
use crate::ports::{CancellationHandle, DbSession};
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::introspector::{
    ExtractedSchema, ExtractionCallbacks, ExtractionOutcome, ExtractionProgressCallback,
    ExtractionWarningCallback, IntrospectionFailure, Introspector,
};

/// The success payload of [`ImportOrchestrator::import`]: every selected
/// schema, fully assembled into a [`SchemaModel`], plus every extension
/// the source database had installed (module docs above: "Extension
/// resolution") and the [`ExternalReferenceNotice`]s assembly computed
/// over the whole selection (module docs above).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ImportOutcome {
    schemas: Vec<SchemaModel>,
    extensions: Vec<Extension>,
    external_reference_notices: Vec<ExternalReferenceNotice>,
}

impl ImportOutcome {
    pub fn new(
        schemas: Vec<SchemaModel>,
        extensions: Vec<Extension>,
        external_reference_notices: Vec<ExternalReferenceNotice>,
    ) -> Self {
        Self {
            schemas,
            extensions,
            external_reference_notices,
        }
    }

    /// Every selected schema's assembled model, in the order the
    /// selection was given (mirroring [`ExtractionOutcome::schemas`]).
    pub fn schemas(&self) -> &[SchemaModel] {
        &self.schemas
    }

    /// Every extension the source database had installed at import time
    /// (`docs/reference/model-files.md`'s Extension section), database-
    /// scoped — never grouped per schema, matching
    /// [`super::introspector::ExtractionOutcome::extensions`]. Each
    /// entry's `install_schema` reference is already corrected against
    /// the whole selection (module docs above: "Extension resolution").
    /// This is the `Vec<Extension>` `specs/project-save-load/` task 4's
    /// canonical writer reads to populate the manifest's own `extensions`
    /// array — reachable from `ImportOutcome::extensions()`, the same
    /// outcome the writer already reads `schemas()` from.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    /// spec.md's Entity extraction exception, made concrete for the whole
    /// import: one entry per reference that resolved outside the
    /// selection, in recording order.
    pub fn external_reference_notices(&self) -> &[ExternalReferenceNotice] {
        &self.external_reference_notices
    }
}

/// The completion callback [`ImportOrchestrator::import`] invokes at most
/// once (module docs above: "Atomic commit, precisely").
pub type ImportOutcomeCallback =
    Box<dyn FnOnce(Result<ImportOutcome, IntrospectionFailure>) + Send>;

/// The three callbacks one [`ImportOrchestrator::import`] call delivers
/// through — `on_progress`/`on_warning` are forwarded to the underlying
/// [`Introspector::extract`] call unchanged (identical types, verbatim
/// pass-through; module docs above explain why [`ImportOutcome`] itself
/// never re-carries warnings), `on_complete` receives this module's own
/// assembled outcome.
pub struct ImportCallbacks {
    pub on_progress: ExtractionProgressCallback,
    pub on_warning: ExtractionWarningCallback,
    pub on_complete: ImportOutcomeCallback,
}

/// Wraps the [`Introspector::extract`] handle: forwards `cancel()` to it
/// (so the underlying extraction is also asked to stop) and additionally
/// flags this module's own completion callback to skip delivery (module
/// docs above: "Atomic commit, precisely").
struct ImportCancellationHandle {
    cancelled: Arc<AtomicBool>,
    inner: Box<dyn CancellationHandle>,
}

impl CancellationHandle for ImportCancellationHandle {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.inner.cancel();
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// The import orchestration service (module docs above). Holds `introspector`
/// as an `Arc<dyn Introspector>`, mirroring `crate::session::SessionRegistry`/
/// `crate::credentials::CredentialLifecycle`'s own constructor-injected,
/// shared-ownership port dependency (their own docs have the full
/// rationale: this service is expected to end up owned the same way, by a
/// `cxx-qt` bridge backing struct with no stack frame of its own to borrow
/// a port from).
pub struct ImportOrchestrator {
    introspector: Arc<dyn Introspector>,
}

impl ImportOrchestrator {
    /// Builds an orchestrator over `introspector`.
    pub fn new(introspector: Arc<dyn Introspector>) -> Self {
        Self { introspector }
    }

    /// Runs the selection → extraction → assembly → atomic commit
    /// pipeline for `schemas` (module docs above: already-decided input,
    /// not a discovery step) over `session`. Returns immediately with a
    /// handle to cancel the in-flight operation; `callbacks.on_progress`/
    /// `on_warning` stream exactly as the underlying extraction reports
    /// them, and `callbacks.on_complete` fires at most once, with either
    /// the extraction failure (unchanged, no assembly attempted) or the
    /// fully assembled [`ImportOutcome`] — never a partial value (module
    /// docs above).
    pub fn import(
        &self,
        session: &dyn DbSession,
        schemas: &[ObjectName],
        callbacks: ImportCallbacks,
    ) -> Box<dyn CancellationHandle> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancelled_for_complete = Arc::clone(&cancelled);
        let on_complete = callbacks.on_complete;

        let extraction_callbacks = ExtractionCallbacks {
            on_progress: callbacks.on_progress,
            on_warning: callbacks.on_warning,
            on_complete: Box::new(move |result| {
                // Best-effort cancellation, mirroring
                // `crate::ports::db_gateway`'s own contract: a cancel
                // requested before this fires suppresses delivery
                // entirely — never a partial `ImportOutcome` (module docs
                // above).
                if cancelled_for_complete.load(Ordering::SeqCst) {
                    return;
                }
                match result {
                    Err(failure) => on_complete(Err(failure)),
                    Ok(outcome) => on_complete(Ok(assemble(outcome))),
                }
            }),
        };

        let inner = self
            .introspector
            .extract(session, schemas, extraction_callbacks);
        Box::new(ImportCancellationHandle { cancelled, inner })
    }
}

/// The assembly step: builds one [`CrossReferenceGraph`] over every
/// schema `outcome` extracted, then builds each [`SchemaModel`] — its
/// entities' own `Reference` fields corrected against the graph — and the
/// whole selection's [`ExternalReferenceNotice`]s from it (module docs
/// above).
fn assemble(outcome: ExtractionOutcome) -> ImportOutcome {
    let graph = build_cross_reference_graph(outcome.schemas());
    let external_reference_notices = graph.external_reference_notices();
    let schemas = outcome
        .schemas()
        .iter()
        .map(|schema| build_schema_model(&graph, schema))
        .collect();
    let extensions = resolve_extensions(outcome.schemas(), outcome.extensions());
    ImportOutcome::new(schemas, extensions, external_reference_notices)
}

/// Corrects every extension's `install_schema` reference against the
/// whole selection (module docs above: "Extension resolution" — plain
/// schema-name membership, not [`CrossReferenceGraph`]).
fn resolve_extensions(schemas: &[ExtractedSchema], extensions: &[Extension]) -> Vec<Extension> {
    let selected_schema_names: HashSet<&str> = schemas
        .iter()
        .map(|schema| schema.name().as_str())
        .collect();
    extensions
        .iter()
        .map(|extension| corrected_extension(&selected_schema_names, extension))
        .collect()
}

/// A corrected copy of `extension`: `install_schema` set `external: false`
/// when its qualified name (a bare schema name, model-files.md's Manifest
/// section) names one of `selected_schema_names`, `true` otherwise; every
/// other field cloned as-is.
fn corrected_extension(selected_schema_names: &HashSet<&str>, extension: &Extension) -> Extension {
    let external = !selected_schema_names.contains(extension.install_schema().qualified_name());
    Extension::new(
        extension.id().clone(),
        extension.name().clone(),
        extension.version().clone(),
        extension.relocatable(),
        extension.install_schema().with_external(external),
        extension.comment().map(str::to_string),
    )
}

/// Registers every relation/routine the whole selection extracted, then
/// records every cross-reference edge — registration always runs first,
/// across every schema, so resolution never depends on visiting order
/// (module docs above; `CrossReferenceGraph`'s own docs guarantee
/// registration/recording order-independence regardless, this ordering is
/// merely the simplest one to read).
fn build_cross_reference_graph(schemas: &[ExtractedSchema]) -> CrossReferenceGraph {
    let mut graph = CrossReferenceGraph::new();
    for schema in schemas {
        register_relations_and_routines(&mut graph, schema);
    }
    for schema in schemas {
        record_table_edges(&mut graph, schema);
        record_view_edges(&mut graph, schema);
        record_sequence_edges(&mut graph, schema);
    }
    graph
}

/// Registers every relation (table, view, materialized view, sequence)
/// and every function of `schema`. Procedures are deliberately not
/// registered: [`EntityNamespace::Routine`] is the trigger-function
/// namespace, and PostgreSQL binds a trigger to a function only
/// (`pg_trigger.tgfoid`), so a procedure named like an unmodeled trigger
/// function must not make that function look modeled.
fn register_relations_and_routines(graph: &mut CrossReferenceGraph, schema: &ExtractedSchema) {
    for table in schema.tables() {
        register(
            graph,
            EntityNamespace::Relation,
            schema.name(),
            table.name(),
        );
        register_columns(graph, schema.name(), table);
    }
    for view in schema.views() {
        register(graph, EntityNamespace::Relation, schema.name(), view.name());
    }
    for materialized_view in schema.materialized_views() {
        register(
            graph,
            EntityNamespace::Relation,
            schema.name(),
            materialized_view.name(),
        );
    }
    for sequence in schema.sequences() {
        register(
            graph,
            EntityNamespace::Relation,
            schema.name(),
            sequence.name(),
        );
    }
    for function in schema.functions() {
        register(
            graph,
            EntityNamespace::Routine,
            schema.name(),
            function.name(),
        );
    }
}

fn record_table_edges(graph: &mut CrossReferenceGraph, schema: &ExtractedSchema) {
    for table in schema.tables() {
        let table_qn = qualified_name(schema.name(), table.name());
        for constraint in table.constraints() {
            if let ConstraintKind::ForeignKey {
                referenced_table, ..
            } = constraint.kind()
            {
                record(
                    graph,
                    &table_qn,
                    CrossReferenceKind::ForeignKey,
                    referenced_table.qualified_name(),
                );
            }
        }
        if let Some(parent) = table.partition_of() {
            record(
                graph,
                &table_qn,
                CrossReferenceKind::PartitionParent,
                parent.qualified_name(),
            );
        }
        for trigger in table.triggers() {
            record(
                graph,
                &table_qn,
                CrossReferenceKind::TriggerFunction,
                trigger.function().qualified_name(),
            );
            if let Some(constraint_table) = trigger.constraint_table() {
                record(
                    graph,
                    &table_qn,
                    CrossReferenceKind::ConstraintTriggerTable,
                    constraint_table.qualified_name(),
                );
            }
        }
    }
}

fn record_view_edges(graph: &mut CrossReferenceGraph, schema: &ExtractedSchema) {
    for view in schema.views() {
        let view_qn = qualified_name(schema.name(), view.name());
        for dependency in view.dependencies() {
            record(
                graph,
                &view_qn,
                CrossReferenceKind::ViewDependency,
                dependency.qualified_name(),
            );
        }
    }
    for materialized_view in schema.materialized_views() {
        let mv_qn = qualified_name(schema.name(), materialized_view.name());
        for dependency in materialized_view.dependencies() {
            record(
                graph,
                &mv_qn,
                CrossReferenceKind::ViewDependency,
                dependency.qualified_name(),
            );
        }
    }
}

fn record_sequence_edges(graph: &mut CrossReferenceGraph, schema: &ExtractedSchema) {
    for sequence in schema.sequences() {
        let sequence_qn = qualified_name(schema.name(), sequence.name());
        if let Some(owned_by) = sequence.owned_by() {
            record(
                graph,
                &sequence_qn,
                CrossReferenceKind::SequenceOwnedBy,
                owned_by.qualified_name(),
            );
        }
    }
}

/// Registers `table`'s own columns, in the [`EntityNamespace::Relation`]
/// namespace, under their full `schema.table.column` qualified name —
/// the only entity kind this module registers at column granularity
/// (every other registration is a whole table/view/materialized
/// view/sequence/function/procedure). This exists solely so
/// [`CrossReferenceKind::SequenceOwnedBy`] — the one edge kind whose
/// target is a column, per model-files.md's `Sequence.ownedBy`
/// (`schema.table.column`) — can resolve internal when the owning
/// column's table really was part of the extraction. Without this, a
/// column-qualified target could never match any table/view/… level
/// registration (different string shape entirely — confirmed by
/// `crate::model::cross_reference`'s own
/// `covers_partition_parent_and_sequence_owned_by_kinds` test, which
/// deliberately registers only the bare table and asserts the column
/// target still resolves external) and every standalone owned sequence
/// would spuriously report an external-reference notice even when its
/// column is genuinely present in the same import — a false positive
/// spec.md's "outside the selected schemas" language does not intend.
/// Registering both the bare table and its columns cannot collide: a
/// `schema.table` string can never equal a `schema.table.column` string.
fn register_columns(graph: &mut CrossReferenceGraph, schema: &ObjectName, table: &Table) {
    for column in table.columns() {
        let table_qn = qualified_name(schema, table.name());
        graph
            .register_entity(
                EntityNamespace::Relation,
                format!("{table_qn}.{}", column.name().as_str()),
            )
            .expect("a qualified name built from already-validated ObjectNames is never blank");
    }
}

/// Registers `object` (owned by `schema`) into `graph`'s `namespace`.
/// Never fails in practice: a qualified name built by joining two already
/// non-blank [`ObjectName`]s can never itself be blank.
fn register(
    graph: &mut CrossReferenceGraph,
    namespace: EntityNamespace,
    schema: &ObjectName,
    object: &ObjectName,
) {
    graph
        .register_entity(namespace, qualified_name(schema, object))
        .expect("a qualified name built from two already-validated ObjectNames is never blank");
}

/// Records one edge from `source` to `target` in `graph`. Never fails in
/// practice: both `source` and `target` here are always built from
/// already-validated [`ObjectName`]/[`crate::model::Reference`] values,
/// which can never be blank.
fn record(graph: &mut CrossReferenceGraph, source: &str, kind: CrossReferenceKind, target: &str) {
    graph.record(source, kind, target).expect(
        "source/target qualified names built from already-validated values are never blank",
    );
}

/// `schema.object`, model-files.md's Reference qualified-name convention.
fn qualified_name(schema: &ObjectName, object: &ObjectName) -> String {
    format!("{}.{}", schema.as_str(), object.as_str())
}

/// Builds the [`SchemaModel`] for one extracted schema, minting its own
/// `id` (module docs above: "Assembly: minting each SchemaModel's own
/// id") and folding `graph`'s resolution back into every entity's own
/// `Reference`-typed fields (module docs above: "folded back into every
/// entity it touches"). Types with no `Reference` field anywhere in their
/// shape (`enum_types`, `domain_types`, `composite_types`, `functions`,
/// `procedures`) are still plain-cloned — there is nothing in them for
/// `graph` to correct.
fn build_schema_model(graph: &CrossReferenceGraph, schema: &ExtractedSchema) -> SchemaModel {
    SchemaModel::new(
        fresh_schema_id(schema.name()),
        schema.name().clone(),
        schema.comment().map(str::to_string),
        schema
            .sequences()
            .iter()
            .map(|sequence| corrected_sequence(graph, sequence))
            .collect(),
        schema.enum_types().to_vec(),
        schema.domain_types().to_vec(),
        schema.composite_types().to_vec(),
        schema
            .tables()
            .iter()
            .map(|table| corrected_table(graph, table))
            .collect(),
        schema
            .views()
            .iter()
            .map(|view| corrected_view(graph, view))
            .collect(),
        schema
            .materialized_views()
            .iter()
            .map(|materialized_view| corrected_materialized_view(graph, materialized_view))
            .collect(),
        schema.functions().to_vec(),
        schema.procedures().to_vec(),
    )
}

/// Returns a copy of `reference` with `external` corrected against
/// `graph`'s `namespace` registrations — the identical resolution
/// [`CrossReferenceGraph`]'s own query methods compute internally
/// (`crate::model::cross_reference`'s own docs: qualified-name membership,
/// not schema-name membership), applied directly to one already-built
/// `Reference` rather than through a recorded edge lookup.
fn resolved(
    graph: &CrossReferenceGraph,
    namespace: EntityNamespace,
    reference: &Reference,
) -> Reference {
    let external = !graph.is_known(namespace, reference.qualified_name());
    reference.with_external(external)
}

/// A corrected copy of `table`: its foreign-key constraints, triggers,
/// and partition membership get their `Reference` fields corrected
/// against `graph`; every other field (columns, non-foreign-key
/// constraints, indexes, row security, RLS policies, partitioning) is
/// unaffected and cloned as-is.
fn corrected_table(graph: &CrossReferenceGraph, table: &Table) -> Table {
    Table::new(
        table.id().clone(),
        table.name().clone(),
        table.comment().map(str::to_string),
        table.unlogged(),
        table.columns().to_vec(),
        table
            .constraints()
            .iter()
            .map(|constraint| corrected_constraint(graph, constraint))
            .collect(),
        table.indexes().to_vec(),
        table
            .triggers()
            .iter()
            .map(|trigger| corrected_trigger(graph, trigger))
            .collect(),
        table.row_security(),
        table.rls_policies().to_vec(),
        table.partitioning().cloned(),
        table
            .partition_membership()
            .map(|membership| corrected_partition_membership(graph, membership)),
    )
}

/// A corrected copy of `constraint`: only [`ConstraintKind::ForeignKey`]'s
/// `referenced_table` carries a `Reference` (module docs above: "index →
/// columns carries no edge here", `crate::model::cross_reference`'s own
/// docs) — every other [`ConstraintKind`] variant is cloned unchanged.
fn corrected_constraint(graph: &CrossReferenceGraph, constraint: &Constraint) -> Constraint {
    let kind = match constraint.kind() {
        ConstraintKind::ForeignKey {
            columns,
            referenced_table,
            referenced_columns,
            on_delete,
            on_update,
            match_type,
            deferrability,
            not_valid,
        } => ConstraintKind::ForeignKey {
            columns: columns.clone(),
            referenced_table: resolved(graph, EntityNamespace::Relation, referenced_table),
            referenced_columns: referenced_columns.clone(),
            on_delete: on_delete.clone(),
            on_update: *on_update,
            match_type: *match_type,
            deferrability: *deferrability,
            not_valid: *not_valid,
        },
        other => other.clone(),
    };
    Constraint::new(constraint.id().clone(), constraint.name().clone(), kind)
}

/// A corrected copy of `trigger`: `function` always carries a
/// [`EntityNamespace::Routine`] `Reference`; `constraint_table` — present
/// only for a `CREATE CONSTRAINT TRIGGER` naming a second legacy table —
/// carries a [`EntityNamespace::Relation`] one. `Trigger` exposes its
/// constraint-trigger facet only through
/// [`Trigger::is_constraint_trigger`]/[`Trigger::deferrable`]/
/// [`Trigger::initially_deferred`]/[`Trigger::constraint_table`] (module
/// docs on [`crate::model::Trigger`]: no raw accessor beyond those
/// projections), which is enough to rebuild it exactly:
/// `is_constraint_trigger() == false` means `None`; otherwise
/// `deferrable()`/`initially_deferred()` round-trip losslessly back to
/// [`Deferrability`], since that type has no state the pair cannot
/// represent.
fn corrected_trigger(graph: &CrossReferenceGraph, trigger: &Trigger) -> Trigger {
    let constraint_trigger = trigger.is_constraint_trigger().then(|| {
        let deferrability = if trigger.deferrable() {
            Deferrability::Deferrable {
                initially_deferred: trigger.initially_deferred(),
            }
        } else {
            Deferrability::NotDeferrable
        };
        let constraint_table = trigger
            .constraint_table()
            .map(|reference| resolved(graph, EntityNamespace::Relation, reference));
        ConstraintTriggerDetails::new(deferrability, constraint_table)
    });

    Trigger::new(
        trigger.id().clone(),
        trigger.name().clone(),
        trigger.timing(),
        trigger.events().to_vec(),
        trigger.level(),
        resolved(graph, EntityNamespace::Routine, trigger.function()),
        trigger.arguments().to_vec(),
        trigger.columns().map(<[String]>::to_vec),
        trigger.when_expression().map(str::to_string),
        trigger.old_transition_table_name().cloned(),
        trigger.new_transition_table_name().cloned(),
        trigger.enabled(),
        constraint_trigger,
        trigger.comment().map(str::to_string),
    )
}

/// A corrected copy of `membership`: `parent` (`partitionOf`) corrected
/// against `graph`; `bound`/`is_default` unaffected.
fn corrected_partition_membership(
    graph: &CrossReferenceGraph,
    membership: &PartitionMembership,
) -> PartitionMembership {
    PartitionMembership::new(
        resolved(graph, EntityNamespace::Relation, membership.parent()),
        membership.bound().to_string(),
        membership.is_default(),
    )
}

/// A corrected copy of `view`: every entry of `dependencies` corrected
/// against `graph`; every other field unaffected.
fn corrected_view(graph: &CrossReferenceGraph, view: &View) -> View {
    View::new(
        view.id().clone(),
        view.name().clone(),
        view.columns().to_vec(),
        view.definition().clone(),
        view.dependencies()
            .iter()
            .map(|dependency| resolved(graph, EntityNamespace::Relation, dependency))
            .collect(),
        view.check_option(),
        view.security_barrier(),
        view.security_invoker(),
        view.comment().map(str::to_string),
    )
}

/// A corrected copy of `materialized_view`: same rationale as
/// [`corrected_view`].
fn corrected_materialized_view(
    graph: &CrossReferenceGraph,
    materialized_view: &MaterializedView,
) -> MaterializedView {
    MaterializedView::new(
        materialized_view.id().clone(),
        materialized_view.name().clone(),
        materialized_view.columns().to_vec(),
        materialized_view.definition().clone(),
        materialized_view
            .dependencies()
            .iter()
            .map(|dependency| resolved(graph, EntityNamespace::Relation, dependency))
            .collect(),
        materialized_view.populated(),
        materialized_view.indexes().to_vec(),
        materialized_view.comment().map(str::to_string),
    )
}

/// A corrected copy of `sequence`: `owned_by`, when present, corrected
/// against `graph`; every other field unaffected.
fn corrected_sequence(graph: &CrossReferenceGraph, sequence: &Sequence) -> Sequence {
    Sequence::new(
        sequence.id().clone(),
        sequence.name().clone(),
        sequence.data_type().clone(),
        sequence.unlogged(),
        sequence.start_value(),
        sequence.increment_by(),
        sequence.min_value(),
        sequence.max_value(),
        sequence.cache_size(),
        sequence.cycle(),
        sequence
            .owned_by()
            .map(|owned_by| resolved(graph, EntityNamespace::Relation, owned_by)),
        sequence.comment().map(str::to_string),
    )
}

/// Mints a fresh, name-derived schema id — this task's own documented
/// seam for task 8 (module docs above), not a merge algorithm. Never
/// fails in practice: `sch_` plus an already non-blank [`ObjectName`] can
/// never itself be blank.
fn fresh_schema_id(name: &ObjectName) -> EntityId {
    EntityId::new(format!("sch_{}", name.as_str())).expect(
        "a schema id built from a non-blank prefix and a non-blank ObjectName is never blank",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        Column, ColumnGenerationRule, Constraint, ConstraintTriggerDetails, DataType,
        Deferrability, Definition, DeleteAction, ExtensionVersion, Function, Language, MatchType,
        MaterializedView, ParallelSafety, PartitionMembership, Procedure, Reference,
        ReferentialAction, RoutineSecurity, RowSecurity, Sequence, SourceCode, Table, Trigger,
        TriggerEvent, TriggerLevel, TriggerTiming, View, ViewColumn, Volatility,
    };
    use crate::ports::fakes::Delivery;
    use crate::reverse_engineering::fakes::FakeIntrospector;
    use crate::reverse_engineering::{ExtractionOutcome, ExtractionPhase, ExtractionProgress};
    use std::sync::Mutex;

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    /// A minimal `DbSession` for tests that need one to hand to
    /// `ImportOrchestrator::import` but never inspect it, mirroring
    /// `super::fakes`'s own `NullSession`.
    struct NullSession;

    impl DbSession for NullSession {
        fn on_unsolicited_disconnect(&self, _listener: crate::ports::DisconnectNotice) {}
    }

    fn empty_table(table_name: &str) -> Table {
        Table::new(
            id(&format!("tbl_{table_name}")),
            name(table_name),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        )
    }

    fn table_with_foreign_key(table_name: &str, referenced_qualified_name: &str) -> Table {
        let fk = Constraint::new(
            id(&format!("con_{table_name}_fk")),
            name(&format!("{table_name}_fk")),
            ConstraintKind::ForeignKey {
                columns: vec!["ref_id".to_string()],
                referenced_table: Reference::new(referenced_qualified_name, false).unwrap(),
                referenced_columns: vec!["id".to_string()],
                on_delete: DeleteAction::NoAction,
                on_update: ReferentialAction::NoAction,
                match_type: MatchType::Simple,
                deferrability: Deferrability::NotDeferrable,
                not_valid: false,
            },
        );
        Table::new(
            id(&format!("tbl_{table_name}")),
            name(table_name),
            None,
            false,
            vec![],
            vec![fk],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        )
    }

    fn table_with_trigger(table_name: &str, function_qualified_name: &str) -> Table {
        let trigger = Trigger::new(
            id(&format!("trg_{table_name}")),
            name(&format!("{table_name}_trg")),
            TriggerTiming::After,
            vec![TriggerEvent::Update],
            TriggerLevel::Row,
            Reference::new(function_qualified_name, false).unwrap(),
            vec![],
            None,
            None,
            None,
            None,
            true,
            None,
            None,
        );
        Table::new(
            id(&format!("tbl_{table_name}")),
            name(table_name),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![trigger],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        )
    }

    /// A table whose trigger is a `CREATE CONSTRAINT TRIGGER` naming a
    /// second, legacy constraint table (Fix 3: `ConstraintTriggerTable`
    /// had zero test coverage before this).
    fn table_with_constraint_trigger_table(
        table_name: &str,
        function_qualified_name: &str,
        constraint_table_qualified_name: &str,
    ) -> Table {
        let trigger = Trigger::new(
            id(&format!("trg_{table_name}")),
            name(&format!("{table_name}_trg")),
            TriggerTiming::After,
            vec![TriggerEvent::Delete],
            TriggerLevel::Row,
            Reference::new(function_qualified_name, false).unwrap(),
            vec![],
            None,
            None,
            None,
            None,
            true,
            Some(ConstraintTriggerDetails::new(
                Deferrability::NotDeferrable,
                Some(Reference::new(constraint_table_qualified_name, false).unwrap()),
            )),
            None,
        );
        Table::new(
            id(&format!("tbl_{table_name}")),
            name(table_name),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![trigger],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        )
    }

    fn table_with_partition_of(table_name: &str, parent_qualified_name: &str) -> Table {
        Table::new(
            id(&format!("tbl_{table_name}")),
            name(table_name),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            Some(PartitionMembership::new(
                Reference::new(parent_qualified_name, false).unwrap(),
                "FOR VALUES FROM (0) TO (100)",
                false,
            )),
        )
    }

    fn table_with_column(table_name: &str, column_name: &str) -> Table {
        let column = Column::new(
            id(&format!("col_{table_name}_{column_name}")),
            name(column_name),
            DataType::new("integer").unwrap(),
            None,
            true,
            ColumnGenerationRule::None,
            None,
        );
        Table::new(
            id(&format!("tbl_{table_name}")),
            name(table_name),
            None,
            false,
            vec![column],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        )
    }

    fn function_named(function_name: &str) -> Function {
        function_with_id(&format!("fn_{function_name}"), function_name)
    }

    fn function_with_id(entity_id: &str, function_name: &str) -> Function {
        Function::new(
            id(entity_id),
            name(function_name),
            vec![],
            DataType::new("trigger").unwrap(),
            false,
            Language::new("plpgsql").unwrap(),
            Volatility::Volatile,
            RoutineSecurity::Invoker,
            vec![],
            false,
            ParallelSafety::Unsafe,
            false,
            100.0,
            0.0,
            SourceCode::new("BEGIN RETURN NEW; END;").unwrap(),
            None,
        )
    }

    fn procedure_with_id(entity_id: &str, procedure_name: &str) -> Procedure {
        Procedure::new(
            id(entity_id),
            name(procedure_name),
            vec![],
            Language::new("sql").unwrap(),
            RoutineSecurity::Invoker,
            vec![],
            SourceCode::new("SELECT 1").unwrap(),
            None,
        )
    }

    fn view_with_dependency(view_name: &str, dependency_qualified_name: &str) -> View {
        View::new(
            id(&format!("vw_{view_name}")),
            name(view_name),
            vec![ViewColumn::new(
                name("x"),
                DataType::new("integer").unwrap(),
                None,
            )],
            Definition::new("SELECT 1").unwrap(),
            vec![Reference::new(dependency_qualified_name, false).unwrap()],
            None,
            false,
            false,
            None,
        )
    }

    fn materialized_view_with_dependency(
        mv_name: &str,
        dependency_qualified_name: &str,
    ) -> MaterializedView {
        MaterializedView::new(
            id(&format!("mvw_{mv_name}")),
            name(mv_name),
            vec![ViewColumn::new(
                name("x"),
                DataType::new("integer").unwrap(),
                None,
            )],
            Definition::new("SELECT 1").unwrap(),
            vec![Reference::new(dependency_qualified_name, false).unwrap()],
            true,
            vec![],
            None,
        )
    }

    fn sequence_owned_by(sequence_name: &str, owner_qualified_name: &str) -> Sequence {
        Sequence::new(
            id(&format!("seq_{sequence_name}")),
            name(sequence_name),
            DataType::new("bigint").unwrap(),
            false,
            1,
            1,
            1,
            9_223_372_036_854_775_807,
            1,
            false,
            Some(Reference::new(owner_qualified_name, false).unwrap()),
            None,
        )
    }

    fn extracted_schema(
        schema_name: &str,
        comment: Option<&str>,
        tables: Vec<Table>,
        views: Vec<View>,
        materialized_views: Vec<MaterializedView>,
        sequences: Vec<Sequence>,
    ) -> ExtractedSchema {
        ExtractedSchema::new(
            name(schema_name),
            comment.map(str::to_string),
            sequences,
            vec![],
            vec![],
            vec![],
            tables,
            views,
            materialized_views,
            vec![],
            vec![],
        )
    }

    fn extracted_schema_with_functions(
        schema_name: &str,
        functions: Vec<Function>,
    ) -> ExtractedSchema {
        ExtractedSchema::new(
            name(schema_name),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            functions,
            vec![],
        )
    }

    fn extracted_schema_with_routines(
        schema_name: &str,
        tables: Vec<Table>,
        functions: Vec<Function>,
        procedures: Vec<Procedure>,
    ) -> ExtractedSchema {
        ExtractedSchema::new(
            name(schema_name),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            tables,
            vec![],
            vec![],
            functions,
            procedures,
        )
    }

    /// An extension row as `extensions::discover` (adapter-pg) would
    /// build it: `install_schema` always `external: false`, the
    /// established placeholder every adapter-pg query module uses
    /// (`schemas.rs`'s own `Reference::new(..., false)` precedent) — this
    /// module's own [`corrected_extension`] is what corrects it.
    fn extension(extension_name: &str, install_schema_name: &str) -> Extension {
        Extension::new(
            id(&format!("ext_{extension_name}")),
            name(extension_name),
            ExtensionVersion::new("1.0").unwrap(),
            true,
            Reference::new(install_schema_name, false).unwrap(),
            None,
        )
    }

    fn orchestrator_with_scripted_extraction(
        outcome: Result<ExtractionOutcome, IntrospectionFailure>,
        delivery: Delivery,
    ) -> (ImportOrchestrator, Arc<FakeIntrospector>) {
        let fake = Arc::new(FakeIntrospector::new());
        fake.script_extract(vec![], vec![], outcome, delivery);
        (
            ImportOrchestrator::new(Arc::clone(&fake) as Arc<dyn Introspector>),
            fake,
        )
    }

    /// The captured-outcome handle [`capture_complete`] hands back
    /// alongside the [`ImportOutcomeCallback`] that feeds it — factored
    /// into its own alias, per clippy's `type_complexity`, mirroring
    /// `super::fakes`'s own `CapturedExtraction`.
    type CapturedImportOutcome = Arc<Mutex<Option<Result<ImportOutcome, IntrospectionFailure>>>>;

    fn capture_complete() -> (CapturedImportOutcome, ImportOutcomeCallback) {
        let captured = Arc::new(Mutex::new(None));
        let captured_for_closure = Arc::clone(&captured);
        let callback: ImportOutcomeCallback =
            Box::new(move |result| *captured_for_closure.lock().unwrap() = Some(result));
        (captured, callback)
    }

    fn callbacks(on_complete: ImportOutcomeCallback) -> ImportCallbacks {
        ImportCallbacks {
            on_progress: Box::new(|_| {}),
            on_warning: Box::new(|_| {}),
            on_complete,
        }
    }

    /// Runs `outcome` through a scripted import and returns the assembled
    /// [`ImportOutcome`].
    fn import_assembled(outcome: ExtractionOutcome) -> ImportOutcome {
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        captured.lock().unwrap().take().unwrap().unwrap()
    }

    /// Saves `import_outcome` through the canonical writer and reopens it
    /// through pass 1 and the loader, the path a fresh import takes before
    /// it can be reopened (`specs/project-save-load/spec.md` criterion 5).
    fn save_and_reload(
        import_outcome: &ImportOutcome,
    ) -> Result<crate::project::LoadedProject, crate::project::ProjectSemanticError> {
        use crate::layout::LayoutSnapshot;
        use crate::project::{FileKind, ProjectWriteInput, validate_project_file, write_project};

        let layout = LayoutSnapshot::new();
        let input = ProjectWriteInput::new(
            import_outcome.schemas(),
            import_outcome.extensions(),
            &layout,
        );
        let file_set = write_project(&input).unwrap();
        let manifest =
            validate_project_file("manifest.json", FileKind::Manifest, file_set.manifest())
                .unwrap();
        let schema_files = file_set
            .schemas()
            .iter()
            .map(|schema_file| {
                let value = validate_project_file(
                    schema_file.path(),
                    FileKind::ModelFile,
                    schema_file.contents(),
                )
                .unwrap();
                (schema_file.path().to_string(), value)
            })
            .collect();
        let layout_value =
            validate_project_file("layout.json", FileKind::LayoutFile, file_set.layout()).unwrap();
        crate::project::load_project(manifest, &schema_files, layout_value)
    }

    #[test]
    fn import_assembles_a_valid_schema_model_from_a_single_extracted_schema() {
        let outcome = ExtractionOutcome::new(vec![extracted_schema(
            "hr",
            Some("Employees and departments"),
            vec![empty_table("employees")],
            vec![],
            vec![],
            vec![],
        )]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let result = captured.lock().unwrap().take().unwrap();
        let import_outcome = result.unwrap();
        assert_eq!(import_outcome.schemas().len(), 1);
        let schema = &import_outcome.schemas()[0];
        assert_eq!(schema.name().as_str(), "hr");
        assert_eq!(schema.comment(), Some("Employees and departments"));
        assert!(!schema.id().as_str().is_empty());
        assert_eq!(schema.format_version(), SchemaModel::CURRENT_FORMAT_VERSION);
        assert_eq!(schema.tables().len(), 1);
        assert_eq!(schema.tables()[0].name().as_str(), "employees");
        assert!(
            import_outcome.external_reference_notices().is_empty(),
            "no reference was recorded at all, so there is nothing to report"
        );
    }

    #[test]
    fn import_assigns_each_schema_a_distinct_non_blank_id() {
        let outcome = ExtractionOutcome::new(vec![
            extracted_schema("hr", None, vec![], vec![], vec![], vec![]),
            extracted_schema("sales", None, vec![], vec![], vec![], vec![]),
        ]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        let ids: Vec<&str> = import_outcome
            .schemas()
            .iter()
            .map(|s| s.id().as_str())
            .collect();
        assert_ne!(ids[0], ids[1]);
        assert!(ids.iter().all(|id| !id.is_empty()));
    }

    #[test]
    fn import_resolves_a_foreign_key_within_the_selection_as_internal() {
        let outcome = ExtractionOutcome::new(vec![extracted_schema(
            "hr",
            None,
            vec![
                table_with_foreign_key("departments", "hr.employees"),
                empty_table("employees"),
            ],
            vec![],
            vec![],
            vec![],
        )]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        assert!(
            import_outcome.external_reference_notices().is_empty(),
            "hr.employees was extracted in the same selection, so this must resolve internal"
        );
    }

    #[test]
    fn import_reports_a_notice_for_a_foreign_key_outside_the_selection() {
        let outcome = ExtractionOutcome::new(vec![extracted_schema(
            "sales",
            None,
            vec![table_with_foreign_key(
                "orders",
                "other_app.legacy_customers",
            )],
            vec![],
            vec![],
            vec![],
        )]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        let notices = import_outcome.external_reference_notices();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].source(), "sales.orders");
        assert_eq!(notices[0].kind(), CrossReferenceKind::ForeignKey);
        assert_eq!(
            notices[0].target_qualified_name(),
            "other_app.legacy_customers"
        );
    }

    #[test]
    fn import_resolves_a_cross_schema_foreign_key_within_the_whole_selection() {
        // hr.departments references sales.head_office — a different
        // schema than its own, but still part of the whole selection.
        let outcome = ExtractionOutcome::new(vec![
            extracted_schema(
                "hr",
                None,
                vec![table_with_foreign_key("departments", "sales.head_office")],
                vec![],
                vec![],
                vec![],
            ),
            extracted_schema(
                "sales",
                None,
                vec![empty_table("head_office")],
                vec![],
                vec![],
                vec![],
            ),
        ]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        assert!(
            import_outcome.external_reference_notices().is_empty(),
            "sales.head_office was extracted as part of the same whole selection"
        );
    }

    #[test]
    fn import_reports_a_notice_for_a_trigger_function_outside_the_selection() {
        let outcome = ExtractionOutcome::new(vec![extracted_schema(
            "sales",
            None,
            vec![table_with_trigger("customers", "audit.log_change")],
            vec![],
            vec![],
            vec![],
        )]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        let notices = import_outcome.external_reference_notices();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].kind(), CrossReferenceKind::TriggerFunction);
        assert_eq!(notices[0].target_qualified_name(), "audit.log_change");
    }

    #[test]
    fn import_resolves_a_trigger_function_within_the_selection() {
        // audit.log_change is registered as a routine (not a relation),
        // and sales.customers' own trigger points at it — proves the
        // TriggerFunction edge resolves against the Routine namespace
        // registration built from `audit`'s own extracted functions, not
        // merely that "nothing was recorded" trivially passes.
        let outcome = ExtractionOutcome::new(vec![
            extracted_schema_with_functions("audit", vec![function_named("log_change")]),
            extracted_schema(
                "sales",
                None,
                vec![table_with_trigger("customers", "audit.log_change")],
                vec![],
                vec![],
                vec![],
            ),
        ]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        assert!(
            import_outcome.external_reference_notices().is_empty(),
            "audit.log_change was extracted as part of the same whole selection"
        );
    }

    #[test]
    fn trigger_function_named_only_by_a_procedure_is_recorded_external() {
        // PostgreSQL binds a trigger to a function (`pg_trigger.tgfoid`),
        // never to a procedure. `x.p` is an unmodeled extension function
        // that shares its name with the user procedure `x.p`, so the
        // trigger's function is not among the modeled functions.
        let outcome = ExtractionOutcome::new(vec![extracted_schema_with_routines(
            "x",
            vec![table_with_trigger("t", "x.p")],
            vec![],
            vec![procedure_with_id("prc_p", "p")],
        )]);

        let import_outcome = import_assembled(outcome);

        let trigger = &import_outcome.schemas()[0].tables()[0].triggers()[0];
        assert_eq!(trigger.function().qualified_name(), "x.p");
        assert!(
            trigger.function().external(),
            "a procedure is not a trigger function"
        );
        let notices = import_outcome.external_reference_notices();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].kind(), CrossReferenceKind::TriggerFunction);
        assert_eq!(notices[0].target_qualified_name(), "x.p");
        save_and_reload(&import_outcome).expect("the fresh import must reopen");
    }

    #[test]
    fn trigger_function_named_by_a_modeled_function_is_internal() {
        let outcome = ExtractionOutcome::new(vec![extracted_schema_with_routines(
            "x",
            vec![table_with_trigger("t", "x.p")],
            vec![function_with_id("fn_p", "p")],
            vec![procedure_with_id("prc_p", "p")],
        )]);

        let import_outcome = import_assembled(outcome);

        let trigger = &import_outcome.schemas()[0].tables()[0].triggers()[0];
        assert!(!trigger.function().external());
        assert!(import_outcome.external_reference_notices().is_empty());
        save_and_reload(&import_outcome).expect("the fresh import must reopen");
    }

    /// The independent oracle for the driven test below, computed from the
    /// scripted inputs alone: a trigger function is modeled exactly when a
    /// selected schema holds a function of that name.
    fn modeled_function_exists(
        functions_by_schema: &[(&str, &[&str])],
        schema_name: &str,
        function_name: &str,
    ) -> bool {
        functions_by_schema
            .iter()
            .any(|(schema, functions)| *schema == schema_name && functions.contains(&function_name))
    }

    #[test]
    fn trigger_function_resolution_follows_modeled_functions_over_every_routine_layout() {
        // Two selected schemas, `a` and `b`, and a third, `c`, that is
        // never selected. `a` holds every subset of the function names
        // {f, g} crossed with every subset of the procedure names {f, g}
        // (16 layouts); `b` holds one of four layouts (nothing, both names
        // as functions, both as procedures, both as each). One trigger in
        // `a` names each of `a.f`, `a.g`, `b.f`, `b.g`, `c.f`, `c.g`:
        // 16 * 4 * 6 = 384 cases, each imported, saved and reloaded.
        const NAMES: [&str; 2] = ["f", "g"];
        let subsets: Vec<Vec<&str>> = (0..4)
            .map(|mask| {
                NAMES
                    .iter()
                    .enumerate()
                    .filter(|(bit, _)| mask & (1 << bit) != 0)
                    .map(|(_, name)| *name)
                    .collect()
            })
            .collect();
        let b_layouts: [(Vec<&str>, Vec<&str>); 4] = [
            (vec![], vec![]),
            (NAMES.to_vec(), vec![]),
            (vec![], NAMES.to_vec()),
            (NAMES.to_vec(), NAMES.to_vec()),
        ];
        let targets: Vec<(&str, &str)> = ["a", "b", "c"]
            .iter()
            .flat_map(|schema| NAMES.iter().map(move |name| (*schema, *name)))
            .collect();
        let routines = |schema: &str, functions: &[&str], procedures: &[&str]| {
            (
                functions
                    .iter()
                    .map(|n| function_with_id(&format!("fn_{schema}_{n}"), n))
                    .collect::<Vec<_>>(),
                procedures
                    .iter()
                    .map(|n| procedure_with_id(&format!("prc_{schema}_{n}"), n))
                    .collect::<Vec<_>>(),
            )
        };

        let mut cases = 0;
        for a_functions in &subsets {
            for a_procedures in &subsets {
                for (b_functions, b_procedures) in &b_layouts {
                    for (target_schema, target_name) in &targets {
                        cases += 1;
                        let (a_fns, a_prcs) = routines("a", a_functions, a_procedures);
                        let (b_fns, b_prcs) = routines("b", b_functions, b_procedures);
                        let trigger_function = format!("{target_schema}.{target_name}");
                        let outcome = ExtractionOutcome::new(vec![
                            extracted_schema_with_routines(
                                "a",
                                vec![table_with_trigger("t", &trigger_function)],
                                a_fns,
                                a_prcs,
                            ),
                            extracted_schema_with_routines("b", vec![], b_fns, b_prcs),
                        ]);
                        let case = format!(
                            "a.functions={a_functions:?} a.procedures={a_procedures:?} \
                             b.functions={b_functions:?} b.procedures={b_procedures:?} \
                             trigger function={trigger_function}"
                        );

                        let import_outcome = import_assembled(outcome);

                        let expect_external = !modeled_function_exists(
                            &[("a", a_functions), ("b", b_functions)],
                            target_schema,
                            target_name,
                        );
                        let schema_a = import_outcome
                            .schemas()
                            .iter()
                            .find(|schema| schema.name().as_str() == "a")
                            .unwrap();
                        let trigger = &schema_a.tables()[0].triggers()[0];
                        assert_eq!(
                            trigger.function().external(),
                            expect_external,
                            "external flag, {case}"
                        );
                        assert_eq!(
                            import_outcome.external_reference_notices().len(),
                            usize::from(expect_external),
                            "notice count, {case}"
                        );
                        if let Err(error) = save_and_reload(&import_outcome) {
                            panic!("the fresh import must reopen ({error:?}), {case}");
                        }
                    }
                }
            }
        }
        assert_eq!(cases, 384);
    }

    #[test]
    fn import_reports_a_notice_for_a_constraint_trigger_table_outside_the_selection() {
        // Fix 3: ConstraintTriggerTable had zero test coverage — every
        // other kind has at least one dedicated test.
        let outcome = ExtractionOutcome::new(vec![
            extracted_schema_with_functions("audit", vec![function_named("log_change")]),
            extracted_schema(
                "sales",
                None,
                vec![table_with_constraint_trigger_table(
                    "orders_audit",
                    "audit.log_change",
                    "legacy.orders_history",
                )],
                vec![],
                vec![],
                vec![],
            ),
        ]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        let notices = import_outcome.external_reference_notices();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].source(), "sales.orders_audit");
        assert_eq!(
            notices[0].kind(),
            CrossReferenceKind::ConstraintTriggerTable
        );
        assert_eq!(notices[0].target_qualified_name(), "legacy.orders_history");
    }

    #[test]
    fn import_resolves_a_constraint_trigger_table_within_the_selection() {
        let outcome = ExtractionOutcome::new(vec![
            extracted_schema_with_functions("audit", vec![function_named("log_change")]),
            extracted_schema(
                "sales",
                None,
                vec![
                    empty_table("orders_history"),
                    table_with_constraint_trigger_table(
                        "orders_audit",
                        "audit.log_change",
                        "sales.orders_history",
                    ),
                ],
                vec![],
                vec![],
                vec![],
            ),
        ]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        assert!(
            import_outcome.external_reference_notices().is_empty(),
            "sales.orders_history was extracted in the same selection"
        );
    }

    #[test]
    fn import_reports_a_notice_for_a_partition_parent_outside_the_selection() {
        let outcome = ExtractionOutcome::new(vec![extracted_schema(
            "sales",
            None,
            vec![table_with_partition_of("orders_2024", "sales.orders")],
            vec![],
            vec![],
            vec![],
        )]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        let notices = import_outcome.external_reference_notices();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].kind(), CrossReferenceKind::PartitionParent);
        assert_eq!(notices[0].target_qualified_name(), "sales.orders");
    }

    #[test]
    fn import_resolves_a_partition_parent_within_the_selection() {
        let outcome = ExtractionOutcome::new(vec![extracted_schema(
            "sales",
            None,
            vec![
                empty_table("orders"),
                table_with_partition_of("orders_2024", "sales.orders"),
            ],
            vec![],
            vec![],
            vec![],
        )]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        assert!(import_outcome.external_reference_notices().is_empty());
    }

    #[test]
    fn import_reports_a_notice_for_a_view_dependency_outside_the_selection() {
        let outcome = ExtractionOutcome::new(vec![extracted_schema(
            "sales",
            None,
            vec![],
            vec![view_with_dependency(
                "v_customer_revenue",
                "other_app.legacy_customers",
            )],
            vec![],
            vec![],
        )]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        let notices = import_outcome.external_reference_notices();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].source(), "sales.v_customer_revenue");
        assert_eq!(notices[0].kind(), CrossReferenceKind::ViewDependency);
    }

    #[test]
    fn import_resolves_a_view_dependency_within_the_selection() {
        // Fix 4: every other resolved kind has a "resolves within the
        // selection" test; ViewDependency only had the "outside" ones
        // below, for both View and MaterializedView.
        let outcome = ExtractionOutcome::new(vec![extracted_schema(
            "sales",
            None,
            vec![empty_table("customers")],
            vec![view_with_dependency(
                "v_customer_revenue",
                "sales.customers",
            )],
            vec![],
            vec![],
        )]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        assert!(
            import_outcome.external_reference_notices().is_empty(),
            "sales.customers was extracted in the same selection"
        );
    }

    #[test]
    fn import_resolves_a_materialized_view_dependency_within_the_selection() {
        let outcome = ExtractionOutcome::new(vec![extracted_schema(
            "inventory",
            None,
            vec![empty_table("products")],
            vec![],
            vec![materialized_view_with_dependency(
                "mv_stock_summary",
                "inventory.products",
            )],
            vec![],
        )]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        assert!(
            import_outcome.external_reference_notices().is_empty(),
            "inventory.products was extracted in the same selection"
        );
    }

    #[test]
    fn import_reports_a_notice_for_a_materialized_view_dependency_outside_the_selection() {
        let outcome = ExtractionOutcome::new(vec![extracted_schema(
            "inventory",
            None,
            vec![],
            vec![],
            vec![materialized_view_with_dependency(
                "mv_stock_summary",
                "other_app.legacy_stock",
            )],
            vec![],
        )]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        let notices = import_outcome.external_reference_notices();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].kind(), CrossReferenceKind::ViewDependency);
        assert_eq!(notices[0].target_qualified_name(), "other_app.legacy_stock");
    }

    #[test]
    fn import_reports_a_notice_for_a_sequence_owned_by_outside_the_selection() {
        let outcome = ExtractionOutcome::new(vec![extracted_schema(
            "sales",
            None,
            vec![],
            vec![],
            vec![],
            vec![sequence_owned_by(
                "invoice_number_seq",
                "other_app.legacy_table.legacy_id",
            )],
        )]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        let notices = import_outcome.external_reference_notices();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].kind(), CrossReferenceKind::SequenceOwnedBy);
        assert_eq!(
            notices[0].target_qualified_name(),
            "other_app.legacy_table.legacy_id"
        );
    }

    #[test]
    fn import_resolves_a_sequence_owned_by_within_the_selection() {
        let outcome = ExtractionOutcome::new(vec![extracted_schema(
            "sales",
            None,
            vec![table_with_column("orders", "order_id")],
            vec![],
            vec![],
            vec![sequence_owned_by(
                "invoice_number_seq",
                "sales.orders.order_id",
            )],
        )]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        assert!(
            import_outcome.external_reference_notices().is_empty(),
            "sales.orders.order_id's own table was extracted in the same selection"
        );
    }

    #[test]
    fn import_reports_a_notice_for_a_sequence_owned_by_a_column_that_does_not_exist_on_an_extracted_table()
     {
        // sales.orders is extracted, but has no `other_column` — proves
        // column registration is precise (registers what the table's
        // own columns actually are), not merely "the table exists".
        let outcome = ExtractionOutcome::new(vec![extracted_schema(
            "sales",
            None,
            vec![table_with_column("orders", "order_id")],
            vec![],
            vec![],
            vec![sequence_owned_by(
                "invoice_number_seq",
                "sales.orders.other_column",
            )],
        )]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        let notices = import_outcome.external_reference_notices();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].kind(), CrossReferenceKind::SequenceOwnedBy);
        assert_eq!(
            notices[0].target_qualified_name(),
            "sales.orders.other_column"
        );
    }

    #[test]
    fn import_forwards_progress_events_to_the_caller_unchanged() {
        let fake = Arc::new(FakeIntrospector::new());
        fake.script_extract(
            vec![ExtractionProgress::PhaseStarted(ExtractionPhase::Tables)],
            vec![],
            Ok(ExtractionOutcome::default()),
            Delivery::Immediate,
        );
        let orchestrator = ImportOrchestrator::new(Arc::clone(&fake) as Arc<dyn Introspector>);
        let progress = Arc::new(Mutex::new(Vec::new()));
        let progress_for_closure = Arc::clone(&progress);
        let (_captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(
            &NullSession,
            &[],
            ImportCallbacks {
                on_progress: Box::new(move |event| {
                    progress_for_closure.lock().unwrap().push(event)
                }),
                on_warning: Box::new(|_| {}),
                on_complete,
            },
        );
        drop(fake);

        assert_eq!(
            *progress.lock().unwrap(),
            vec![ExtractionProgress::PhaseStarted(ExtractionPhase::Tables)]
        );
    }

    #[test]
    fn import_forwards_warnings_to_the_caller_unchanged() {
        let fake = Arc::new(FakeIntrospector::new());
        let warning = crate::reverse_engineering::ImportWarning::PrivilegeDenied {
            phase: ExtractionPhase::Tables,
            qualified_name: "sales.secret_ledger".to_string(),
        };
        fake.script_extract(
            vec![],
            vec![warning.clone()],
            Ok(ExtractionOutcome::default()),
            Delivery::Immediate,
        );
        let orchestrator = ImportOrchestrator::new(Arc::clone(&fake) as Arc<dyn Introspector>);
        let warnings = Arc::new(Mutex::new(Vec::new()));
        let warnings_for_closure = Arc::clone(&warnings);
        let (_captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(
            &NullSession,
            &[],
            ImportCallbacks {
                on_progress: Box::new(|_| {}),
                on_warning: Box::new(move |w| warnings_for_closure.lock().unwrap().push(w)),
                on_complete,
            },
        );
        drop(fake);

        assert_eq!(*warnings.lock().unwrap(), vec![warning]);
    }

    #[test]
    fn import_reports_the_extraction_failure_and_builds_no_outcome() {
        let (orchestrator, fake) = orchestrator_with_scripted_extraction(
            Err(IntrospectionFailure::ConnectionLost),
            Delivery::Immediate,
        );
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        assert_eq!(
            captured.lock().unwrap().take(),
            Some(Err(IntrospectionFailure::ConnectionLost))
        );
    }

    #[test]
    fn cancelling_before_drain_prevents_the_import_outcome_from_being_delivered() {
        let (orchestrator, fake) = orchestrator_with_scripted_extraction(
            Ok(ExtractionOutcome::default()),
            Delivery::Deferred,
        );
        let (captured, on_complete) = capture_complete();

        let handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        handle.cancel();
        fake.drain_pending();

        assert!(handle.is_cancelled());
        assert!(
            captured.lock().unwrap().is_none(),
            "a cancelled import must never deliver an outcome — never a partial model"
        );
    }

    #[test]
    fn draining_a_deferred_import_without_cancelling_delivers_the_outcome() {
        let outcome = ExtractionOutcome::new(vec![extracted_schema(
            "hr",
            None,
            vec![],
            vec![],
            vec![],
            vec![],
        )]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Deferred);
        let (captured, on_complete) = capture_complete();

        let handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        fake.drain_pending();

        assert!(!handle.is_cancelled());
        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        assert_eq!(import_outcome.schemas().len(), 1);
    }

    #[test]
    fn the_returned_handle_reports_cancelled_after_cancel_is_called() {
        let (orchestrator, fake) = orchestrator_with_scripted_extraction(
            Ok(ExtractionOutcome::default()),
            Delivery::Deferred,
        );
        let (_captured, on_complete) = capture_complete();

        let handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        assert!(!handle.is_cancelled());
        handle.cancel();
        assert!(handle.is_cancelled());
        fake.drain_pending();
    }

    /// Walks one assembled [`SchemaModel`]'s own `Reference`-typed fields
    /// — every field [`record_table_edges`]/[`record_view_edges`]/
    /// [`record_sequence_edges`] record an edge for — and returns
    /// `(source_qualified_name, kind, reference)` for each. Used by the
    /// Fix 1 regression test below to prove those *stored* fields, not
    /// just the parallel notices list, agree with the graph's resolution.
    fn assembled_reference_fields(
        schema: &SchemaModel,
    ) -> Vec<(String, CrossReferenceKind, Reference)> {
        let mut refs = Vec::new();
        for table in schema.tables() {
            let table_qn = qualified_name(schema.name(), table.name());
            for constraint in table.constraints() {
                if let ConstraintKind::ForeignKey {
                    referenced_table, ..
                } = constraint.kind()
                {
                    refs.push((
                        table_qn.clone(),
                        CrossReferenceKind::ForeignKey,
                        referenced_table.clone(),
                    ));
                }
            }
            if let Some(parent) = table.partition_of() {
                refs.push((
                    table_qn.clone(),
                    CrossReferenceKind::PartitionParent,
                    parent.clone(),
                ));
            }
            for trigger in table.triggers() {
                refs.push((
                    table_qn.clone(),
                    CrossReferenceKind::TriggerFunction,
                    trigger.function().clone(),
                ));
                if let Some(constraint_table) = trigger.constraint_table() {
                    refs.push((
                        table_qn.clone(),
                        CrossReferenceKind::ConstraintTriggerTable,
                        constraint_table.clone(),
                    ));
                }
            }
        }
        for view in schema.views() {
            let view_qn = qualified_name(schema.name(), view.name());
            for dependency in view.dependencies() {
                refs.push((
                    view_qn.clone(),
                    CrossReferenceKind::ViewDependency,
                    dependency.clone(),
                ));
            }
        }
        for materialized_view in schema.materialized_views() {
            let mv_qn = qualified_name(schema.name(), materialized_view.name());
            for dependency in materialized_view.dependencies() {
                refs.push((
                    mv_qn.clone(),
                    CrossReferenceKind::ViewDependency,
                    dependency.clone(),
                ));
            }
        }
        for sequence in schema.sequences() {
            let sequence_qn = qualified_name(schema.name(), sequence.name());
            if let Some(owned_by) = sequence.owned_by() {
                refs.push((
                    sequence_qn.clone(),
                    CrossReferenceKind::SequenceOwnedBy,
                    owned_by.clone(),
                ));
            }
        }
        refs
    }

    #[test]
    fn assembled_entities_own_reference_fields_agree_with_external_reference_notices() {
        // Fix 1 regression guard: every helper below builds its Reference
        // with a literal `external: false` (e.g. `Reference::new(target,
        // false)`), regardless of whether `target` is actually part of
        // this selection. Before this fix, `build_schema_model` cloned
        // extracted entities verbatim, so an entity whose target lies
        // outside the selection kept that literal `false` forever, even
        // though the parallel `external_reference_notices()` list
        // correctly reported it as external — the two halves could
        // silently disagree. Every kind gets one internal and one
        // external instance here, proving the disagreement is impossible
        // in either direction, not merely that "some" field got
        // corrected.
        let outcome = ExtractionOutcome::new(vec![
            extracted_schema_with_functions("audit", vec![function_named("log_change")]),
            extracted_schema(
                "sales",
                None,
                vec![
                    empty_table("emp"),
                    table_with_foreign_key("dept_int", "sales.emp"),
                    table_with_foreign_key("dept_ext", "other_app.customers"),
                    table_with_trigger("cust_int", "audit.log_change"),
                    table_with_trigger("cust_ext", "other_app.audit_fn"),
                    empty_table("orders_history"),
                    table_with_constraint_trigger_table(
                        "inv_int",
                        "audit.log_change",
                        "sales.orders_history",
                    ),
                    table_with_constraint_trigger_table(
                        "inv_ext",
                        "audit.log_change",
                        "other_app.invoices_history",
                    ),
                    empty_table("orders"),
                    table_with_partition_of("orders_2024_int", "sales.orders"),
                    table_with_partition_of("orders_2024_ext", "other_app.orders"),
                    table_with_column("prod", "pid"),
                ],
                vec![
                    view_with_dependency("v_int", "sales.emp"),
                    view_with_dependency("v_ext", "other_app.legacy"),
                ],
                vec![
                    materialized_view_with_dependency("mv_int", "sales.emp"),
                    materialized_view_with_dependency("mv_ext", "other_app.legacy"),
                ],
                vec![
                    sequence_owned_by("seq_int", "sales.prod.pid"),
                    sequence_owned_by("seq_ext", "other_app.legacy.legacy_id"),
                ],
            ),
        ]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        let notices = import_outcome.external_reference_notices();
        assert_eq!(
            notices.len(),
            7,
            "one external instance per kind: foreign key, trigger \
             function, constraint trigger table, partition parent, view \
             dependency, materialized view dependency, sequence owned by"
        );

        let refs: Vec<_> = import_outcome
            .schemas()
            .iter()
            .flat_map(assembled_reference_fields)
            .collect();
        assert!(!refs.is_empty());
        for (source, kind, reference) in &refs {
            let reported = notices.iter().any(|notice| {
                notice.source() == source
                    && notice.kind() == *kind
                    && notice.target_qualified_name() == reference.qualified_name()
            });
            assert_eq!(
                reference.external(),
                reported,
                "{source} {kind:?} -> {}: the entity's own stored Reference \
                 must report external() == {reported} to match whether this \
                 edge appears in external_reference_notices()",
                reference.qualified_name(),
            );
        }
    }

    #[test]
    fn an_empty_extraction_outcome_assembles_no_schemas_or_notices() {
        let (orchestrator, fake) = orchestrator_with_scripted_extraction(
            Ok(ExtractionOutcome::default()),
            Delivery::Immediate,
        );
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        assert!(import_outcome.schemas().is_empty());
        assert!(import_outcome.external_reference_notices().is_empty());
    }

    #[test]
    fn an_extraction_outcome_with_no_extensions_assembles_none() {
        let outcome = ExtractionOutcome::new(vec![extracted_schema(
            "hr",
            None,
            vec![],
            vec![],
            vec![],
            vec![],
        )]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        assert!(import_outcome.extensions().is_empty());
    }

    #[test]
    fn import_marks_an_extension_internal_when_its_install_schema_was_selected() {
        // fixtures/acme.sql's own pgcrypto, installed into `public` --
        // `public` is part of this scripted selection, so it must resolve
        // internal (model-files.md's Manifest section: "false when that
        // schema has its own entry in schemas").
        let outcome = ExtractionOutcome::new(vec![extracted_schema(
            "public",
            None,
            vec![],
            vec![],
            vec![],
            vec![],
        )])
        .with_extensions(vec![extension("pgcrypto", "public")]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        let extensions = import_outcome.extensions();
        assert_eq!(extensions.len(), 1);
        assert_eq!(extensions[0].name().as_str(), "pgcrypto");
        assert!(
            !extensions[0].install_schema().external(),
            "public was part of the selection, so this must resolve internal"
        );
    }

    #[test]
    fn import_marks_an_extension_external_when_its_install_schema_was_not_selected() {
        // fixtures/acme.sql's own citext/pgcrypto/btree_gist: all three
        // installed into `public`, outside the fixture's own four
        // imported schemas (model-files.md's Manifest Example) -- the
        // manifest's own worked example this proves in miniature.
        let outcome = ExtractionOutcome::new(vec![extracted_schema(
            "hr",
            None,
            vec![],
            vec![],
            vec![],
            vec![],
        )])
        .with_extensions(vec![extension("citext", "public")]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        let extensions = import_outcome.extensions();
        assert_eq!(extensions.len(), 1);
        assert!(
            extensions[0].install_schema().external(),
            "public was never part of the selection, so this must resolve external"
        );
    }

    #[test]
    fn import_resolves_each_extension_independently_against_the_same_selection() {
        // Two extensions installed into two different schemas, only one
        // of which was selected -- proves resolution is per-extension,
        // not a single blanket verdict for the whole outcome.
        let outcome = ExtractionOutcome::new(vec![extracted_schema(
            "public",
            None,
            vec![],
            vec![],
            vec![],
            vec![],
        )])
        .with_extensions(vec![
            extension("pgcrypto", "public"),
            extension("postgis", "other_app_schema"),
        ]);
        let (orchestrator, fake) =
            orchestrator_with_scripted_extraction(Ok(outcome), Delivery::Immediate);
        let (captured, on_complete) = capture_complete();

        let _handle = orchestrator.import(&NullSession, &[], callbacks(on_complete));
        drop(fake);

        let import_outcome = captured.lock().unwrap().take().unwrap().unwrap();
        let extensions = import_outcome.extensions();
        assert_eq!(extensions.len(), 2);
        let by_name = |n: &str| extensions.iter().find(|e| e.name().as_str() == n).unwrap();
        assert!(!by_name("pgcrypto").install_schema().external());
        assert!(by_name("postgis").install_schema().external());
    }
}
