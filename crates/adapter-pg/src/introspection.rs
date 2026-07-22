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
//! submodule that owns the query itself.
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
//! ## Inherent method now, `impl Introspector` later (`gateway.rs`'s own precedent)
//!
//! [`PgIntrospector`] does not yet `impl Introspector for PgIntrospector`
//! -- the trait requires both `discover_schemas` and `extract`, and this
//! task lands only the first. `crate::gateway`'s own module doc already
//! established this exact split for `DbGateway`/`TokioPostgresDbGateway`
//! ("task 14 deliberately deferred [the trait impl] until all three
//! methods had a real implementation to pair together"); this module
//! repeats it rather than shipping a stub `extract` with no test coverage
//! of its own. Tasks 11-14 add `extract`'s own entity-kind queries; the
//! task that lands the last of them adds `impl Introspector for
//! PgIntrospector`.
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
//! constructors) is a legitimate future refactor once app-level wiring
//! (task 23) has a concrete reason to avoid the second worker-thread
//! pool; nothing at this task's scope needs it decided now (YAGNI), and
//! the doc comment above states the trade-off explicitly rather than
//! leaving it to be rediscovered.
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
pub mod version;

use pg_schema_core::ports::{CancellationHandle, DbSession};
use pg_schema_core::reverse_engineering::{IntrospectionFailure, SchemaDiscoveryCallback};

use crate::gateway;
use crate::runtime::BackgroundRuntime;

/// The `tokio-postgres` `Introspector` implementation (ADR-008). See this
/// module's own doc for why it is not yet `impl Introspector` and why it
/// owns its own `BackgroundRuntime` rather than sharing the gateway's.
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
}
