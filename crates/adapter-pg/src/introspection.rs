//! Catalog introspection: the `Introspector` port (`pg_schema_core`
//! task 6) implemented against real `tokio-postgres` sessions (ADR-008).
//!
//! Task 9 (`specs/reverse-engineering/tasks.md:18`) landed only the
//! `version` submodule -- the PG 14-17 catalog version-compatibility
//! layer later tasks use to pick the pg_catalog query variant for
//! whichever supported major the connected server actually is. This task
//! (10, `tasks.md:19`) adds [`PgIntrospector`] -- the first concrete
//! `Introspector` implementation this module hosts -- and its first
//! operation, [`PgIntrospector::discover_schemas`], plus the `schemas`
//! submodule that owns the query itself. This task (11, `tasks.md:20`)
//! adds the `pg_catalog` query modules for four of `extract`'s nine
//! phases -- `tables` (tables, columns, and identity columns' own
//! backing sequences), `enum_types`, `domain_types`, and
//! `composite_types` -- plus `paren_text`, the small shared text
//! primitive `tables`/`domain_types` both need to decompose a piece of
//! `pg_catalog` deparser output further than the deparser itself
//! produces. None of the four is wired into any `PgIntrospector` method
//! yet, inherent or trait: see "`impl Introspector for PgIntrospector`"
//! below for why `extract` itself does not exist as any callable method
//! until the task that lands its last remaining phase's own queries
//! (tasks 12-14). Task 12 (`tasks.md:21`) added
//! `constraints_and_indexes`, folding constraints and standalone indexes
//! into `tables`' own output. This task (13, `tasks.md:22`) adds `views`
//! (views and materialized views, including view-on-view/cross-schema
//! `dependencies` derived from `pg_depend`/`pg_rewrite`, and a
//! materialized view's own indexes) and `routines` (ordinary functions
//! and procedures, `prokind IN ('f', 'p')`, full argument lists including
//! defaults). This task (14, `tasks.md:23`) adds the last three query
//! modules -- `triggers`, `rls_policies` (each folding into `Table` the
//! same way `constraints_and_indexes` already does, module docs on
//! `triggers.rs`/`rls_policies.rs`), and `sequences` (a standalone
//! top-level array, `ExtractionPhase::Sequences`, task 6's own
//! nine-variant enum) -- and, with every entity kind this crate covers
//! now landed, [`PgIntrospector::extract`] plus the `impl Introspector
//! for PgIntrospector` block this module's own "`impl Introspector for
//! PgIntrospector`" section below already named as this task's own job.
//! `extensions` was deliberately **not** built here despite
//! `tasks.md:23`'s own wording naming it: `docs/reference/model-files.md`'s
//! Extension section and its own catalog-fidelity audit (commit
//! `2683d45`) already settled that extensions are database-scoped facts
//! owned by the manifest (`specs/project-save-load/` task 1), not this
//! per-schema import -- `crate::model` had no `Extension` type at all at
//! this task's own scope, confirmed by this task rereading that section
//! directly, the same stale-wording divergence task 4's own commit
//! already handled for `crate::model`'s own coverage list.
//!
//! `specs/project-save-load/tasks.md` task 3 closes that gap: the
//! `extensions` submodule (below) queries `pg_extension` once per whole
//! database, unscoped to any schema selection (that submodule's own
//! module doc: "Not scoped to the import selection, on purpose"), and
//! [`run_extraction`] now calls it once per [`PgIntrospector::extract`],
//! attaching the result to [`ExtractionOutcome`] via
//! [`ExtractionOutcome::with_extensions`] -- a flat, whole-operation field
//! alongside `schemas`, not a tenth [`ExtractionPhase`]/ninth-plus-one
//! phase (`pg_schema_core::reverse_engineering::introspector`'s own module
//! doc explains why that enum stays untouched).
//!
//! Every entity kind versus every PG 14-17 catalog-surface difference
//! this task's own coverage touches was checked against
//! `introspection::version`'s own PG 14-17 scope and found to need no
//! version-specific query variant: `pg_attribute.attidentity`/
//! `attgenerated` (PG 10/12), `pg_partitioned_table`/
//! `relispartition`/`pg_get_partkeydef` (partitioning, PG 10),
//! `pg_constraint.convalidated` (PG 12), and `format_type`/
//! `pg_get_expr`/the domain-collation-override subquery (long-stable) are
//! all already present, with identical behavior, on every PG
//! 14-17 major this project supports -- unlike, for instance,
//! model-files.md's own `nullsNotDistinct`/`onDeleteSetColumns` fields
//! (PG 15+ syntax, task 12's own scope), nothing this task's own four
//! query modules read was ever added or changed within the PG 14-17
//! window itself. A genuine omission would be a task 9-scaffold finding
//! worth flagging (this task's own brief allows for one); this is
//! instead a checked, negative finding, recorded here rather than left
//! for a later reader to re-derive.
//!
//! ## Recovering a queryable connection (task 10's own architectural seam)
//!
//! `discover_schemas` takes the same opaque `session: &dyn
//! pg_schema_core::ports::DbSession` every `Introspector` operation does
//! -- `pg_schema_core::ports::db_gateway`'s "Recovering a concrete
//! session" section (added by this task) is the full mechanism: `DbSession`
//! carries an `Any` supertrait for exactly this, so `crate::gateway`'s own
//! `recover_client` -- this module's one call into `gateway` -- downcasts
//! it straight to `gateway::session::PgSession` and hands back a
//! `Arc<tokio_postgres::Client>` this module can move into its own
//! `'static` background job.
//!
//! ## `impl Introspector for PgIntrospector` (`gateway.rs`'s own precedent)
//!
//! Tasks 10-13 built [`PgIntrospector::discover_schemas`] and every
//! entity-kind query module `extract` needs as inherent methods/free
//! functions only, with no `impl Introspector for PgIntrospector` block
//! at all -- the trait requires both `discover_schemas` and `extract`
//! together, and until this task, the latter had no entity-kind queries
//! left to assemble. `crate::gateway`'s own module doc already
//! established the exact shape this task follows for `DbGateway`/
//! `TokioPostgresDbGateway` ("task 14 deliberately deferred [the trait
//! impl] until all three methods had a real implementation to pair
//! together"): [`PgIntrospector::discover_schemas`] and
//! [`PgIntrospector::extract`] both stay `pub fn` inherent methods (so
//! every existing caller written against `discover_schemas` before this
//! task keeps compiling unchanged -- Rust's method resolution favors an
//! applicable inherent method over a trait method of the same name), and
//! the `impl Introspector for PgIntrospector` block below simply
//! delegates each trait method to its own inherent counterpart rather
//! than recursing or duplicating logic.
//!
//! ## `extract`: one job, nine phases, the `Tables` phase alone chaining
//! four query modules
//!
//! [`run_extraction`] is `extract`'s own job body (mirroring
//! `discover_schemas`'s `schemas::discover` call, one level deeper since
//! this operation has nine phases instead of one query): it resolves the
//! connected server's own [`version::CatalogVersion`] live (below), reads
//! every selected schema's own `COMMENT ON SCHEMA` text (`ExtractedSchema::new`'s
//! own `comment` parameter -- no other module in this crate reads it, so
//! `extract` is the one place that must), then runs every entity-kind
//! `discover` this crate now has, scoped to `schemas`, firing
//! [`pg_schema_core::reverse_engineering::ExtractionProgress::PhaseStarted`]/
//! `PhaseCompleted` around each one. Eight of the nine
//! [`pg_schema_core::reverse_engineering::ExtractionPhase`] variants each
//! wrap exactly one `discover` call; `Tables` wraps four in sequence --
//! `tables::discover` then `constraints_and_indexes::discover` then
//! `triggers::discover` then `rls_policies::discover`, each rebuilding
//! the previous call's own `Vec<(ObjectName, Table)>` (every one of those
//! four modules' own docs names this exact chain) -- since
//! model-files.md nests constraints/indexes/triggers/RLS policies under
//! `Table` with no phase of their own (`pg_schema_core::reverse_engineering::introspector`'s
//! own module doc, "Phases: one per top-level entity array"). `Views`/
//! `MaterializedViews` and `Functions`/`Procedures` are each *two*
//! phases sharing *one* underlying query call
//! (`views::discover`/`routines::discover` each already return both
//! entity kinds together, `views.rs`/`routines.rs`'s own
//! `ViewsAndMaterializedViews`/`FunctionsAndProcedures` structs) --
//! `run_extraction` fires both `PhaseStarted` events before the shared
//! call and both `PhaseCompleted` events (each with its own, independent
//! `object_count`) after it, rather than inventing a query split neither
//! module needs, since module docs above already settle that "phase" and
//! "object type" name the same axis at this port's level, not "one query
//! per phase."
//!
//! ## Resolving `CatalogVersion` live: a genuine new query, and its
//! failure mapping
//!
//! `constraints_and_indexes::discover`/`views::discover` both take a
//! `catalog_version: version::CatalogVersion` parameter that, before this
//! task, every caller in this crate (every existing unit and integration
//! test) hard-coded to `CatalogVersion::V17` -- nothing before `extract`
//! ever needed to resolve one from a live connection.
//! [`resolve_live_catalog_version`] is that missing piece:
//! `current_setting('server_version_num')` (confirmed live, this task's
//! own probe: reads back `"170010"` against the `db` container's own PG
//! 17), parsed via [`version::parse_server_version_num`] and resolved via
//! [`version::resolve_catalog_version`] -- `version`'s own module doc
//! already named both as "pure and testable" but with "executing that
//! query at all... out of this task's scope," deferred to "whichever
//! task first needs it," which is this one.
//!
//! `version::resolve_catalog_version` can fail two ways --
//! `UnsupportedCatalogVersion::BelowSupportedRange` (should already be
//! unreachable behind `gateway::version`'s own connection-level gate;
//! refused here anyway, defense in depth, that module's own documented
//! stance) and `::AboveSupportedRange` (genuinely reachable: the
//! connection gate has no ceiling, `gateway::version`'s own doc) -- and
//! `pg_schema_core::reverse_engineering::IntrospectionFailure` has
//! exactly one variant, `ConnectionLost`, to report either through. This
//! is a deliberate reuse of this crate's own established uniform
//! mapping, not a new decision: every `discover` in this crate already
//! "reports connection failures on any query... uniformly as
//! `ConnectionLost`" (every query module's own doc, verbatim), and this
//! extends that same single-variant discipline to "any whole-operation
//! blocking condition," not only a literal transport-level failure --
//! `IntrospectionFailure` is adapter-agnostic by design (that type's own
//! doc) specifically so a real payload never leaks across the port
//! boundary, and adding a second variant only for this one call site,
//! against a condition this app's own PRD scope (PG 14-17) makes
//! unreachable in practice, would be speculative surface a real caller
//! has no way to act on any differently than it already acts on
//! `ConnectionLost` (spec.md names only "connection lost mid-import...
//! aborts with a clear message" for this port; it does not distinguish a
//! version-resolution failure as its own user-facing case). Flagged here
//! explicitly, not silently decided: if a future task ever needs to
//! surface spec.md's *other* Catalog introspection exception ("Unsupported
//! server version: import refused with a clear message") through this
//! specific path with its own distinct message, that is a new
//! `IntrospectionFailure` variant `pg_schema_core` would need to add
//! deliberately, not something this task invents unbacked.
//!
//! ## Degraded paths: retried once, then a uniform whole-operation abort
//! -- `on_warning` investigated and found unreachable, not merely unwired
//!
//! `tasks.md`'s own division of labor names task 14's line as entity-kind
//! introspection and task 15's own line (`tasks.md:24`), separately, as
//! "privilege skips as warnings, single retry on transient errors,
//! connection-loss abort." Task 14 left `callbacks.on_warning` accepted
//! but never invoked, explicitly deferring the question of *how* a single
//! privilege-denied or transient-failed object could ever be told apart
//! from a whole-query failure to this task. Task 15 investigated that
//! question live rather than guessing at a design, with this finding:
//!
//! **A genuine per-object skip cannot be constructed honestly for any
//! query this crate issues.** Every `pg_get_*` deparser this crate calls
//! (`pg_get_viewdef`, `pg_get_functiondef`, `pg_get_function_sqlbody`,
//! `pg_get_constraintdef`, `pg_get_indexdef`, `pg_get_triggerdef`,
//! `pg_get_partkeydef`, and every `pg_get_expr` call site -- index
//! predicates/expressions, RLS policy `USING`/`WITH CHECK`, column
//! defaults, partition bounds) was live-probed (`docker exec` against the
//! `db` container's own `acme` database, a throwaway role granted
//! **only** `USAGE` on a throwaway schema, zero `SELECT`/`EXECUTE` grants
//! on any object inside it -- rolled back / dropped afterward, `acme`
//! itself never modified) and every single one succeeded with no
//! privilege error. PostgreSQL grants `EXECUTE` on every built-in
//! function (including these) to `PUBLIC` by default (confirmed against
//! the current `ddl-priv.html` docs), and none of them perform any
//! *further* ACL check against the object they describe once its
//! `pg_catalog` row is visible at all -- and that visibility is itself
//! unconditional. PostgreSQL grants `SELECT` on ordinary system catalogs
//! (`pg_class`, `pg_proc`, and the like) to `PUBLIC` by default,
//! independent of any schema-level grant, so every row this crate's
//! queries touch is visible to any connected role regardless of
//! `USAGE` on the schema the described object lives in (live-verified
//! directly: a throwaway role with zero privilege on a throwaway schema
//! -- explicit `REVOKE ALL ON SCHEMA ... FROM PUBLIC`, no `USAGE`
//! granted back -- still sees that schema's table via
//! `SELECT relname FROM pg_class WHERE relname = 'no_usage_tbl'`; rolled
//! back / dropped afterward, `acme` itself never modified). Task 10's
//! `has_schema_privilege` gate is a separate, orthogonal mechanism -- it
//! decides which schemas this crate ever queries at all, not why
//! catalog rows within a queried schema are visible once asked for.
//! `query_retry`'s own module doc has the complete live-verified
//! table (including the one *reachable* privilege-denial mode found: a
//! whole-`pg_catalog`-relation `REVOKE SELECT ... FROM PUBLIC`, which
//! fails every row of that query at once -- SQLSTATE `42501`,
//! `permission denied for table pg_proc` -- and so is exactly as
//! "whole-operation" as a genuine connection loss, never a single
//! object). Given that, spec.md's "objects the user lacks privileges for
//! ... skipped ... as a warning" is *already* satisfied, vacuously, by
//! task 10's existing schema-selection gate: a role that can select a
//! schema at all can read every catalog-describable fact about every
//! object inside it, for every entity kind this crate covers.
//!
//! `run_extraction` therefore still never calls `callbacks.on_warning`
//! -- not because the case was left unhandled, but because this task
//! confirmed live that the case `ImportWarning::PrivilegeDenied` exists
//! to report cannot arise from this crate's actual query set. Building a
//! per-object skip/warning path for a condition that cannot occur would
//! be speculative surface with no real caller ever able to exercise it
//! (KISS/YAGNI); `tests/degraded_paths_integration.rs`'s own
//! `privilege_denied_on_a_whole_catalog_table_aborts_rather_than_silently_omitting_data`
//! test encodes this finding as a permanent regression check: the one
//! genuinely reachable privilege-denial scenario aborts cleanly via the
//! existing `ConnectionLost` path, exactly like any other whole-query
//! failure, rather than silently producing an incomplete model.
//!
//! What *did* change this task: every `discover` call in this crate
//! (introspection.rs's own two queries and every entity-kind module's
//! own, ~26 call sites total) now runs through
//! [`query_retry::query_with_retry`], a shared, single-retry wrapper
//! classifying real PostgreSQL SQLSTATE codes (`query_retry`'s own module
//! doc has the full derivation and live verification, including the
//! `statement_timeout`-induced `57014` case
//! `tests/degraded_paths_integration.rs` exercises end to end). A
//! transient error that recovers on retry is invisible to the caller (no
//! warning, silent success); one that survives the retry falls straight
//! through to the same uniform `Err(IntrospectionFailure::ConnectionLost)`
//! whole-operation abort every query failure already produced before this
//! task -- `run_extraction`'s `?` on each `discover` call already gives
//! spec.md's "connection lost ... aborts ... no corrupt/half-populated
//! model" for free, since it never constructs a partial `ExtractionOutcome`
//! before every phase has succeeded, and this task's own live probing
//! confirmed no `discover` in this crate needed any change to that
//! structure to make it true for a *real*, severed connection too
//! (`tests/degraded_paths_integration.rs`'s own connection-loss test).
//!
//! ## Its own `BackgroundRuntime`, deliberately
//!
//! [`PgIntrospector`] owns a dedicated [`crate::runtime::BackgroundRuntime`]
//! of its own, built the same way [`crate::TokioPostgresDbGateway::new`]
//! builds its own -- not a handle borrowed or shared from the gateway.
//! plan.md's touchpoint line ("progress/cancellation on the existing
//! runtime") is satisfied by this: [`BackgroundRuntime`] is itself "the
//! existing runtime" -- the one concurrency mechanism ADR-006 sanctions
//! across this whole crate -- and this struct reuses that mechanism
//! exactly as built by task 13, rather than inventing a second one. It
//! does not, however, reuse the *specific instance* the gateway happens
//! to own: `BackgroundRuntime` exposes no way to hand out a shared
//! reference to itself today (its `submit` takes `&self`, but nothing
//! after it constructs one lets a second struct borrow it across the
//! `'static` boundary a spawned job needs), and a `tokio_postgres::Client`
//! query call has no runtime affinity of its own -- it is a plain message
//! send to whichever background task is driving the connection, wherever
//! *that* task happens to be running -- so a query submitted on this
//! struct's own runtime against a `Client` whose driving task lives on
//! the gateway's runtime works correctly regardless. Sharing a single
//! instance (via an `Arc<BackgroundRuntime>` threaded into both structs'
//! constructors) was a candidate future refactor pending a concrete reason
//! to avoid the second worker-thread pool; app-level wiring
//! (`specs/reverse-engineering/tasks.md` task 23) has since investigated
//! and settled the question with a live measurement rather than leaving it
//! open — two full `BackgroundRuntime` constructions cost on the order of
//! 2-4 ms total against task 23's own 2 s cold-start budget (roughly
//! 0.1-0.2% of it), so sharing a single instance was judged not worth the
//! constructor-signature/lifetime churn across two adapters for a YAGNI
//! concern that never materialized. **Decision: the two-runtime design
//! stays as documented here — no sharing refactor was performed.** See
//! `crates/app/tests/cold_start_integration.rs`'s own "Live investigation:
//! does the second `BackgroundRuntime` worker-thread pool matter to cold
//! start?" module-doc section for the full measurement and reasoning.
//!
//! `pub`, all the way down to `version`'s own items: this crate's own
//! `qml_smoke_probe`-precedent rule (`lib.rs`'s own comment on this
//! module) exempts an unused-in-crate `pub` item from `dead_code` only
//! when every module on its path to the crate root is `pub` too.
//!
//! ## Wrapped in `gateway::panic_safe`, as defense-in-depth (cascade finding F2)
//!
//! `discover_schemas`'s submitted job is wrapped in
//! [`gateway::panic_safe::panic_safe`], mirroring
//! [`crate::TokioPostgresDbGateway::test_connection`]/`open_session`'s own
//! use of the exact same wrapper (`gateway.rs`'s own "Flow" section) --
//! `runtime.rs`'s own "Panic policy" documents that a `BackgroundRuntime`
//! job which panics never invokes `on_complete` at all, which would
//! permanently hang this operation's caller with no error, worse than
//! spec.md's "connection lost mid-import aborts with a clear message."
//! `gateway::panic_safe`'s own module doc had never needed elevating past
//! `gateway`'s own private visibility until now -- reused here verbatim
//! (module declaration widened to `pub(crate)`, the function itself was
//! already `pub(crate)`) rather than duplicated, since it is
//! adapter-agnostic: nothing about it is specific to `test_connection`'s
//! or `open_session`'s own domain types.
//!
//! This is a genuinely separate, complementary measure, not a substitute
//! for fixing a *known* panic at its root: the row-mapping panic cascade
//! finding F1 identified (`schemas::to_schema_names`'s own doc has the
//! full story) is fixed directly at the site it occurs, so no panic ever
//! reaches this wrapper for that case at all. What this wrapper guards
//! against is any *other*, truly unexpected panic in the job -- a defect
//! not yet known, not a way to paper over one that is.

mod schemas;
// `pub mod`, not `mod`: task 11 lands the pg_catalog query modules for
// four of `extract`'s nine phases (tables/columns/identity sequences,
// enum types, domain types, composite types) with no `extract` caller
// yet -- `extract` itself is not implemented, as any method (inherent or
// trait), until the task that lands the last remaining phase's own
// queries (this module's own doc: "the task that lands the last of them
// adds `impl Introspector for PgIntrospector`"). Each module is `pub`,
// down to its own `discover` function, for the identical reason
// `version` already is (comment on that line, repeated here rather than
// cross-referenced, since both now apply independently): an
// unused-in-crate `pub` item is exempt from the `dead_code` lint only
// when every module on its path to the crate root is `pub` too.
pub mod composite_types;
pub mod constraints_and_indexes;
pub mod domain_types;
pub mod enum_types;
pub mod extensions;
mod paren_text;
mod query_retry;
pub mod rls_policies;
pub mod routines;
pub mod sequences;
pub mod tables;
pub mod triggers;
pub mod version;
pub mod views;

use std::collections::HashMap;

use pg_schema_core::model::{
    CompositeType, DomainType, EnumType, Extension, Function, MaterializedView, ObjectName,
    Procedure, Sequence, Table, View,
};
use pg_schema_core::ports::{CancellationHandle, DbSession};
use pg_schema_core::reverse_engineering::{
    ExtractedSchema, ExtractionCallbacks, ExtractionOutcome, ExtractionPhase, ExtractionProgress,
    ExtractionProgressCallback, IntrospectionFailure, Introspector, SchemaDiscoveryCallback,
};
use tokio_postgres::Client;

use crate::gateway;
use crate::runtime::BackgroundRuntime;
use version::CatalogVersion;

/// The `tokio-postgres` `Introspector` implementation (ADR-008). See this
/// module's own doc for the `impl Introspector for PgIntrospector` shape
/// below and why it owns its own `BackgroundRuntime` rather than sharing
/// the gateway's.
pub struct PgIntrospector {
    runtime: BackgroundRuntime,
}

impl PgIntrospector {
    /// Builds the introspector, starting its own dedicated background
    /// runtime -- mirrors `TokioPostgresDbGateway::new`'s own shape and
    /// its own failure mode (OS resource exhaustion only).
    pub fn new() -> std::io::Result<Self> {
        Ok(Self {
            runtime: BackgroundRuntime::new()?,
        })
    }

    /// Lists every non-system schema visible to `session`'s connected
    /// role -- see `pg_schema_core::reverse_engineering::Introspector::discover_schemas`
    /// for the full port contract this satisfies (fire-and-forget,
    /// cancellation, the "empty `Ok` list is itself the zero-visible-
    /// schemas exception" reading), and `schemas`'s own module doc for the
    /// query itself and exactly what "non-system" and "privilege-aware"
    /// mean against `pg_catalog`.
    ///
    /// Needs no per-version query variant: `pg_namespace` and
    /// `has_schema_privilege` are stable across every ADR-008-supported
    /// major (14-17), so unlike future entity-introspection queries, this
    /// operation never consults `introspection::version` at all -- a
    /// deliberate omission, not an oversight.
    #[tracing::instrument(name = "pg.discover_schemas", skip(self, session, on_complete))]
    pub fn discover_schemas(
        &self,
        session: &dyn DbSession,
        on_complete: SchemaDiscoveryCallback,
    ) -> Box<dyn CancellationHandle> {
        let client = gateway::recover_client(session);

        self.runtime.submit(
            gateway::panic_safe::panic_safe(
                async move {
                    match client {
                        Some(client) => schemas::discover(&client).await,
                        None => {
                            tracing::warn!(
                                "discover_schemas found no queryable connection on this session"
                            );
                            Err(IntrospectionFailure::ConnectionLost)
                        }
                    }
                },
                || {
                    tracing::error!(
                        "discover_schemas job panicked; reporting ConnectionLost as the \
                         documented fallback (see gateway::panic_safe's module doc)"
                    );
                    Err(IntrospectionFailure::ConnectionLost)
                },
            ),
            on_complete,
        )
    }

    /// Extracts every entity in `schemas` from `session`'s connected
    /// database -- see `pg_schema_core::reverse_engineering::Introspector::extract`
    /// for the full port contract this satisfies, and this module's own
    /// doc ("`extract`: one job, nine phases...", "Resolving
    /// `CatalogVersion` live...", "Degraded paths...") for exactly how
    /// [`run_extraction`] fulfils it. Fire-and-forget/cancellation/
    /// panic-safety mirror [`PgIntrospector::discover_schemas`] exactly,
    /// one call deeper.
    #[tracing::instrument(name = "pg.extract", skip(self, session, callbacks))]
    pub fn extract(
        &self,
        session: &dyn DbSession,
        schemas: &[ObjectName],
        callbacks: ExtractionCallbacks,
    ) -> Box<dyn CancellationHandle> {
        let client = gateway::recover_client(session);
        let schemas = schemas.to_vec();
        let ExtractionCallbacks {
            on_progress,
            on_warning: _on_warning,
            on_complete,
        } = callbacks;

        self.runtime.submit(
            gateway::panic_safe::panic_safe(
                async move {
                    match client {
                        Some(client) => run_extraction(&client, &schemas, on_progress).await,
                        None => {
                            tracing::warn!("extract found no queryable connection on this session");
                            Err(IntrospectionFailure::ConnectionLost)
                        }
                    }
                },
                || {
                    tracing::error!(
                        "extract job panicked; reporting ConnectionLost as the documented \
                         fallback (see gateway::panic_safe's module doc)"
                    );
                    Err(IntrospectionFailure::ConnectionLost)
                },
            ),
            on_complete,
        )
    }
}

impl Introspector for PgIntrospector {
    fn discover_schemas(
        &self,
        session: &dyn DbSession,
        on_complete: SchemaDiscoveryCallback,
    ) -> Box<dyn CancellationHandle> {
        self.discover_schemas(session, on_complete)
    }

    fn extract(
        &self,
        session: &dyn DbSession,
        schemas: &[ObjectName],
        callbacks: ExtractionCallbacks,
    ) -> Box<dyn CancellationHandle> {
        self.extract(session, schemas, callbacks)
    }
}

/// `extract`'s own job body (module doc above): resolves the connected
/// server's own [`CatalogVersion`] live, reads every selected schema's
/// own comment, runs every entity-kind `discover` this crate has, firing
/// `on_progress` around each of the nine [`ExtractionPhase`]s, and
/// assembles the final [`ExtractionOutcome`] via [`assemble_outcome`]. A
/// `?` on any `discover` call aborts the whole operation immediately
/// (module doc: "Degraded paths"), so no partial `ExtractionOutcome` is
/// ever constructed.
async fn run_extraction(
    client: &Client,
    schemas: &[ObjectName],
    on_progress: ExtractionProgressCallback,
) -> Result<ExtractionOutcome, IntrospectionFailure> {
    let catalog_version = resolve_live_catalog_version(client).await?;
    let schema_comments = fetch_schema_comments(client, schemas).await?;

    // Whole-database, unscoped to `schemas` -- no `ExtractionPhase`/
    // progress event of its own (module doc above: "extensions was
    // deliberately not built here" / the paragraph following it).
    let extensions = extensions::discover(client).await?;

    on_progress(ExtractionProgress::PhaseStarted(ExtractionPhase::Sequences));
    let sequences = sequences::discover(client, schemas).await?;
    on_progress(ExtractionProgress::PhaseCompleted {
        phase: ExtractionPhase::Sequences,
        object_count: sequences.len(),
    });

    on_progress(ExtractionProgress::PhaseStarted(ExtractionPhase::EnumTypes));
    let enum_types = enum_types::discover(client, schemas).await?;
    on_progress(ExtractionProgress::PhaseCompleted {
        phase: ExtractionPhase::EnumTypes,
        object_count: enum_types.len(),
    });

    on_progress(ExtractionProgress::PhaseStarted(
        ExtractionPhase::DomainTypes,
    ));
    let domain_types = domain_types::discover(client, schemas).await?;
    on_progress(ExtractionProgress::PhaseCompleted {
        phase: ExtractionPhase::DomainTypes,
        object_count: domain_types.len(),
    });

    on_progress(ExtractionProgress::PhaseStarted(
        ExtractionPhase::CompositeTypes,
    ));
    let composite_types = composite_types::discover(client, schemas).await?;
    on_progress(ExtractionProgress::PhaseCompleted {
        phase: ExtractionPhase::CompositeTypes,
        object_count: composite_types.len(),
    });

    // `Tables`: one phase, four chained query modules (module doc above).
    on_progress(ExtractionProgress::PhaseStarted(ExtractionPhase::Tables));
    let tables = tables::discover(client, schemas).await?;
    let tables =
        constraints_and_indexes::discover(client, schemas, catalog_version, tables).await?;
    let tables = triggers::discover(client, schemas, tables).await?;
    let tables = rls_policies::discover(client, schemas, tables).await?;
    on_progress(ExtractionProgress::PhaseCompleted {
        phase: ExtractionPhase::Tables,
        object_count: tables.len(),
    });

    // `Views`/`MaterializedViews`: two phases sharing one query call.
    on_progress(ExtractionProgress::PhaseStarted(ExtractionPhase::Views));
    on_progress(ExtractionProgress::PhaseStarted(
        ExtractionPhase::MaterializedViews,
    ));
    let views::ViewsAndMaterializedViews {
        views,
        materialized_views,
    } = views::discover(client, schemas, catalog_version).await?;
    on_progress(ExtractionProgress::PhaseCompleted {
        phase: ExtractionPhase::Views,
        object_count: views.len(),
    });
    on_progress(ExtractionProgress::PhaseCompleted {
        phase: ExtractionPhase::MaterializedViews,
        object_count: materialized_views.len(),
    });

    // `Functions`/`Procedures`: two phases sharing one query call.
    on_progress(ExtractionProgress::PhaseStarted(ExtractionPhase::Functions));
    on_progress(ExtractionProgress::PhaseStarted(
        ExtractionPhase::Procedures,
    ));
    let routines::FunctionsAndProcedures {
        functions,
        procedures,
    } = routines::discover(client, schemas).await?;
    on_progress(ExtractionProgress::PhaseCompleted {
        phase: ExtractionPhase::Functions,
        object_count: functions.len(),
    });
    on_progress(ExtractionProgress::PhaseCompleted {
        phase: ExtractionPhase::Procedures,
        object_count: procedures.len(),
    });

    Ok(assemble_outcome(
        schemas,
        schema_comments,
        extensions,
        sequences,
        enum_types,
        domain_types,
        composite_types,
        tables,
        views,
        materialized_views,
        functions,
        procedures,
    ))
}

/// `SELECT current_setting('server_version_num')` -- confirmed live
/// against the `db` container's own PG 17 (module doc above); a plain
/// digit string (`"170010"`), the exact shape
/// [`version::parse_server_version_num`] already expects.
const SERVER_VERSION_NUM_QUERY: &str = "SELECT current_setting('server_version_num')";

/// Resolves the connected server's own [`CatalogVersion`] live (module
/// doc above, "Resolving `CatalogVersion` live"). Every failure path --
/// the query itself failing, an unparseable result (never observed live
/// against any real PostgreSQL server, `version`'s own module doc), or a
/// major PostgreSQL has no query variant for -- maps uniformly to
/// [`IntrospectionFailure::ConnectionLost`], this crate's own established
/// single-variant discipline (module doc above has the full reasoning).
async fn resolve_live_catalog_version(
    client: &Client,
) -> Result<CatalogVersion, IntrospectionFailure> {
    let rows = match query_retry::query_with_retry(client, SERVER_VERSION_NUM_QUERY, &[]).await {
        Ok(rows) => rows,
        Err(source) => {
            tracing::warn!(%source, "server_version_num discovery query failed");
            return Err(IntrospectionFailure::ConnectionLost);
        }
    };
    let Some(row) = rows.first() else {
        tracing::error!("server_version_num discovery returned no row; reporting ConnectionLost");
        return Err(IntrospectionFailure::ConnectionLost);
    };
    let raw: String = row.get(0);

    let Some(parsed) = version::parse_server_version_num(&raw) else {
        tracing::error!(
            raw = %raw,
            "extract could not parse server_version_num; reporting ConnectionLost"
        );
        return Err(IntrospectionFailure::ConnectionLost);
    };

    version::resolve_catalog_version(parsed).map_err(|source| {
        tracing::error!(
            %source,
            server_version_num = parsed,
            "extract's server reports a catalog version this layer has no query variant for; \
             reporting ConnectionLost (module doc above, \"Resolving CatalogVersion live\")"
        );
        IntrospectionFailure::ConnectionLost
    })
}

/// Every selected schema's own `COMMENT ON SCHEMA` text -- `ExtractedSchema::new`'s
/// own `comment` parameter, which no query module besides this one reads
/// (module doc above). `None` (no `HashMap` entry, or an entry whose
/// value is itself `None`) for a schema with no comment set, handled
/// uniformly by [`assemble_outcome`]'s own lookup.
const SCHEMA_COMMENTS_QUERY: &str = "\
    SELECT n.nspname, pg_catalog.obj_description(n.oid, 'pg_namespace') \
    FROM pg_catalog.pg_namespace n \
    WHERE n.nspname = ANY($1)";

async fn fetch_schema_comments(
    client: &Client,
    schemas: &[ObjectName],
) -> Result<HashMap<String, Option<String>>, IntrospectionFailure> {
    let schema_names: Vec<&str> = schemas.iter().map(ObjectName::as_str).collect();
    match query_retry::query_with_retry(client, SCHEMA_COMMENTS_QUERY, &[&schema_names]).await {
        Ok(rows) => Ok(rows
            .into_iter()
            .map(|row| {
                let name: String = row.get(0);
                let comment: Option<String> = row.get(1);
                (name, comment)
            })
            .collect()),
        Err(source) => {
            tracing::warn!(%source, "schema comment discovery query failed");
            Err(IntrospectionFailure::ConnectionLost)
        }
    }
}

/// Groups `items` by their owning schema's own name -- the same
/// `(schema, T)` -> per-schema grouping shape every query module in this
/// crate already returns, generalized once here for [`assemble_outcome`]
/// to apply across all nine entity kinds identically.
fn group_by_schema<T>(items: Vec<(ObjectName, T)>) -> HashMap<String, Vec<T>> {
    let mut grouped: HashMap<String, Vec<T>> = HashMap::new();
    for (schema, item) in items {
        grouped
            .entry(schema.as_str().to_string())
            .or_default()
            .push(item);
    }
    grouped
}

/// Assembles one [`ExtractedSchema`] per entry in `schemas`, in the exact
/// order given (the port's own contract: `ExtractionOutcome`'s own doc,
/// "every selected schema's extracted entities, in the order the
/// selection was given"), pulling each entity kind's own rows for that
/// schema out of its already-grouped map. A schema named in `schemas`
/// that no entity-kind query ever returned a row for (an empty schema)
/// still gets its own `ExtractedSchema`, with every array empty -- the
/// grouping maps simply have no entry for it, and `unwrap_or_default`
/// reports that as `Vec::new()`, not a missing schema.
// Mirrors `ExtractedSchema::new`'s own `#[allow]` -- every parameter here
// but `extensions` is one of that constructor's own arguments, forwarded
// through unchanged; `table.rs`'s own `#[allow]` comment states the
// general "flat record, no cross-field relationship to group away"
// policy both follow. `extensions` is the one whole-outcome, non-per-schema
// exception (module doc above): it bypasses `group_by_schema`/
// `ExtractedSchema::new` entirely and attaches straight onto the returned
// `ExtractionOutcome` via `with_extensions` below.
#[allow(clippy::too_many_arguments)]
fn assemble_outcome(
    schemas: &[ObjectName],
    mut schema_comments: HashMap<String, Option<String>>,
    extensions: Vec<Extension>,
    sequences: Vec<(ObjectName, Sequence)>,
    enum_types: Vec<(ObjectName, EnumType)>,
    domain_types: Vec<(ObjectName, DomainType)>,
    composite_types: Vec<(ObjectName, CompositeType)>,
    tables: Vec<(ObjectName, Table)>,
    views: Vec<(ObjectName, View)>,
    materialized_views: Vec<(ObjectName, MaterializedView)>,
    functions: Vec<(ObjectName, Function)>,
    procedures: Vec<(ObjectName, Procedure)>,
) -> ExtractionOutcome {
    let mut sequences = group_by_schema(sequences);
    let mut enum_types = group_by_schema(enum_types);
    let mut domain_types = group_by_schema(domain_types);
    let mut composite_types = group_by_schema(composite_types);
    let mut tables = group_by_schema(tables);
    let mut views = group_by_schema(views);
    let mut materialized_views = group_by_schema(materialized_views);
    let mut functions = group_by_schema(functions);
    let mut procedures = group_by_schema(procedures);

    let extracted_schemas = schemas
        .iter()
        .map(|schema| {
            let key = schema.as_str();
            ExtractedSchema::new(
                schema.clone(),
                schema_comments.remove(key).flatten(),
                sequences.remove(key).unwrap_or_default(),
                enum_types.remove(key).unwrap_or_default(),
                domain_types.remove(key).unwrap_or_default(),
                composite_types.remove(key).unwrap_or_default(),
                tables.remove(key).unwrap_or_default(),
                views.remove(key).unwrap_or_default(),
                materialized_views.remove(key).unwrap_or_default(),
                functions.remove(key).unwrap_or_default(),
                procedures.remove(key).unwrap_or_default(),
            )
        })
        .collect();

    ExtractionOutcome::new(extracted_schemas).with_extensions(extensions)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use pg_schema_core::ports::DisconnectNotice;
    use pg_schema_core::reverse_engineering::{
        ExtractionOutcomeCallback, ExtractionWarningCallback,
    };

    use super::*;

    /// Generous bound for a purely hermetic (no Docker, no network) job.
    const TEST_BOUND: Duration = Duration::from_secs(5);

    /// A minimal `DbSession` double that is deliberately *not* a
    /// `PgSession` -- `gateway::recover_client_tests`'s own
    /// `returns_none_for_a_session_that_is_not_a_pg_session` precedent,
    /// reused here to prove `PgIntrospector::extract`'s own `None`
    /// fallback without needing a real Docker container (Docker-backed
    /// coverage of the real query pipeline lives in
    /// `tests/extract_integration.rs`).
    struct NotAPgSession;
    impl DbSession for NotAPgSession {
        fn on_unsolicited_disconnect(&self, _listener: DisconnectNotice) {}
    }

    fn recv_extract_outcome(
        introspector: &PgIntrospector,
    ) -> Result<ExtractionOutcome, IntrospectionFailure> {
        let (tx, rx) = mpsc::channel();
        let on_complete: ExtractionOutcomeCallback = Box::new(move |outcome| {
            let _ = tx.send(outcome);
        });
        let on_progress: ExtractionProgressCallback = Box::new(|_event| {});
        let on_warning: ExtractionWarningCallback = Box::new(|_warning| {});

        let _handle = introspector.extract(
            &NotAPgSession,
            &[],
            ExtractionCallbacks {
                on_progress,
                on_warning,
                on_complete,
            },
        );

        rx.recv_timeout(TEST_BOUND)
            .expect("extract must report an outcome within the test bound")
    }

    #[test]
    fn extract_reports_connection_lost_for_a_session_with_no_queryable_client() {
        let introspector = PgIntrospector::new().unwrap();
        assert_eq!(
            recv_extract_outcome(&introspector),
            Err(IntrospectionFailure::ConnectionLost)
        );
    }

    #[test]
    fn extract_is_reachable_through_the_introspector_trait_object() {
        // Proves the `impl Introspector for PgIntrospector` block itself
        // (module doc: "`impl Introspector for PgIntrospector`") -- a
        // `Box<dyn Introspector>` can call `extract`, not only
        // `PgIntrospector`'s own inherent method.
        let introspector: Box<dyn Introspector> = Box::new(PgIntrospector::new().unwrap());
        let (tx, rx) = mpsc::channel();
        let on_complete: ExtractionOutcomeCallback = Box::new(move |outcome| {
            let _ = tx.send(outcome);
        });

        let _handle = introspector.extract(
            &NotAPgSession,
            &[],
            ExtractionCallbacks {
                on_progress: Box::new(|_event| {}),
                on_warning: Box::new(|_warning| {}),
                on_complete,
            },
        );

        let outcome = rx
            .recv_timeout(TEST_BOUND)
            .expect("extract must report an outcome within the test bound");
        assert_eq!(outcome, Err(IntrospectionFailure::ConnectionLost));
    }

    #[test]
    fn discover_schemas_is_reachable_through_the_introspector_trait_object() {
        // Same proof as above, for the other trait method -- both must be
        // reachable via `dyn Introspector`, not only inherently.
        let introspector: Box<dyn Introspector> = Box::new(PgIntrospector::new().unwrap());
        let (tx, rx) = mpsc::channel();

        let _handle = introspector.discover_schemas(
            &NotAPgSession,
            Box::new(move |outcome| {
                let _ = tx.send(outcome);
            }),
        );

        let outcome = rx
            .recv_timeout(TEST_BOUND)
            .expect("discover_schemas must report an outcome within the test bound");
        assert_eq!(outcome, Err(IntrospectionFailure::ConnectionLost));
    }
}
