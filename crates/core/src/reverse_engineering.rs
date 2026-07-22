//! `reverse_engineering` — the domain service that imports an existing
//! PostgreSQL database into an ADR-007 model (plan.md's touchpoints:
//! "`reverse_engineering/` domain service (import orchestration, merge
//! service, identity rules), new `Introspector` port"). Task 6
//! (`specs/reverse-engineering/tasks.md`) added the
//! [`introspector::Introspector`] port itself and the value types its
//! operations produce and consume — progress, degraded-path warnings,
//! and the extraction outcome. This task (7) adds
//! [`orchestrator::ImportOrchestrator`] — the service that drives it
//! (selection → extraction → assembly → atomic commit; see that module's
//! own docs for exactly what "assembly" and "atomic commit" mean at this
//! layer, and for the documented seam it leaves for task 8). Task 8 adds
//! [`merge::merge_schemas`] — the merge/identity-rules service that
//! reconciles a fresh import against an *existing* model on re-import,
//! superseding [`orchestrator::fresh_schema_id`]'s own minimal seam once
//! there is a prior model to reconcile against (see `merge`'s own module
//! docs for the identity rules, the rename-vs-drop+add exception, and why
//! no raw-OID field was added anywhere in this crate to build it).
//!
//! ## Why this is a separate module from `crate::model`
//!
//! `crate::model` owns the ADR-007 *entity* shapes (`Table`, `View`, …)
//! — pure data, no notion of where it came from or how it is obtained.
//! This module owns the *service* that produces a populated model from a
//! live database: the port contract an adapter implements
//! (`crates/adapter-pg`, tasks 9-16) and the process-level concepts
//! (progress, degraded-path warnings, cancellation) that only make sense
//! once introspection is a running operation, not a static shape.
//!
//! ## Session threading
//!
//! [`introspector::Introspector`]'s operations take `&dyn
//! crate::ports::DbSession` (plan.md: "issuing read-only pg_catalog
//! queries ... over the session obtained from connection-management's
//! DbGateway") — the same session type the caller (task 7's
//! orchestration service) already holds via that port, so no second
//! session-establishment step exists. `DbSession`'s own docs already
//! anticipate this: "Later features that actually run queries over a
//! live session (reverse-engineering, data-browsing) extend this port
//! with the operations they need." How a concrete `Introspector`
//! implementation recovers a queryable connection from that opaque
//! reference — most likely downcasting to its own concrete session type,
//! since the same adapter crate implements both `DbGateway` and
//! `Introspector` — is left to whichever adapter-pg task first
//! implements this port (tasks 9-16); nothing at this task's scope needs
//! that decided, since this task ships no implementation, only the port
//! and a wholly in-memory `FakeIntrospector` (`fakes`) for task 7's
//! orchestration-service tests to script against.

#[cfg(test)]
pub(crate) mod fakes;
mod introspector;
mod merge;
mod orchestrator;

pub use introspector::{
    ExtractedSchema, ExtractionCallbacks, ExtractionOutcome, ExtractionOutcomeCallback,
    ExtractionPhase, ExtractionProgress, ExtractionProgressCallback, ExtractionWarningCallback,
    ImportWarning, IntrospectionFailure, Introspector, SchemaDiscoveryCallback,
};
pub use merge::{MergeEntityKind, MergeNotice, MergeOutcome, merge_schemas};
pub use orchestrator::{ImportCallbacks, ImportOrchestrator, ImportOutcome, ImportOutcomeCallback};
