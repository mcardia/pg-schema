//! Pure Rust view-model logic behind the import wizard's `cxx-qt` bridge
//! (`crate::import_wizard`, `specs/reverse-engineering/tasks.md` task 21):
//! session lookup, schema discovery, import orchestration, and the
//! per-attempt cancellation-race guard. Mirrors `crate::view_model`'s own
//! `ConnectionOpsState` in shape and rationale (docs/standards/TESTING.md:
//! "logic lives in Rust view-models per CXX-QT.md") — read that module
//! first; this one follows its established conventions rather than
//! inventing new ones.
//!
//! ## Reaching an already-connected session — no second, parallel
//! session-tracking mechanism
//!
//! [`ImportWizardState::discover_schemas`]/[`ImportWizardState::start_import`]
//! both take a [`DefinitionId`], the exact identifier
//! `crate::view_model::ConnectionOpsState::connect` already registers a live
//! session under in `pg_schema_core::session::SessionRegistry`. This state
//! holds an `Arc<SessionRegistry>` — the composition root hands it the
//! *same* instance `crate::connection_manager::qobject::ConnectionManagerBridge::session_registry`
//! exposes, never a second, independent one — and looks a session up
//! through `SessionRegistry::with_session` (this task's own addition to
//! that type, `crates/core/src/session.rs`) each time an operation starts.
//! [`SessionLookupError::NoLiveSession`] is this module's own answer for
//! "the requested id has no live session right now": the bridge maps it to
//! `pg_schema_core::session::SessionRegistryError::NotConnected`'s own
//! catalog key (`error-session-not-connected`) rather than minting a
//! parallel key with the identical meaning — the same reuse
//! `crate::connection_manager`'s own `ConnectRequestError::NotFound`
//! already makes for `DefinitionsError::NotFound`'s key.
//!
//! ## Per-attempt result tokens (mirrors `ConnectionOpsState` exactly)
//!
//! `discover_attempt`/`import_attempt` are monotonic counters, each shared
//! (`Arc`) with the completion closure(s) the in-flight
//! `discover_schemas`/`start_import` call built for that attempt — the
//! identical mechanism `crate::view_model::ConnectionOpsState`'s own
//! "Per-attempt result tokens" doc explains in full: the underlying port's
//! cancellation contract only promises "best effort" (a callback may still
//! fire after `cancel()` returns), so this state must independently
//! guarantee a late result never reaches the bridge once the user has
//! cancelled or started a newer attempt of the same kind.
//! [`ImportWizardState::invalidate_discover_attempt`]/
//! [`ImportWizardState::invalidate_import_attempt`] (called by the bridge's
//! `cancelDiscoverSchemas`/`cancelImport`, alongside the returned handle's
//! own `cancel()`) bump the counter again, so nothing scripted before that
//! point can still reach a caller. Unlike `discover_schemas`'s single
//! `on_result` callback, `start_import`'s three callbacks
//! (`on_progress`/`on_warning`/`on_complete`) all share the *same* token —
//! a cancelled or superseded attempt drops every one of them uniformly,
//! not just the final outcome, so a stray late progress tick can never
//! reach a QML surface that has already moved on to a different step.
//!
//! ## Warnings: wired for real, deliberately thin (this task's own
//! resolution of the "warnings report" open question)
//!
//! Earlier in this session, `pg_schema_core::reverse_engineering::introspector`'s
//! own `ImportWarning` doc and `crates/adapter-pg/src/introspection.rs`'s
//! "Degraded paths" module doc were both corrected after a live-verified
//! finding: no `Introspector` implementation this crate ships today has a
//! reachable path to construct an `ImportWarning::PrivilegeDenied` — a
//! privilege denial surfaces as a whole-operation
//! `IntrospectionFailure::ConnectionLost` abort instead, "the same
//! disposition as connection loss." `ImportCallbacks::on_warning` is,
//! nonetheless, a real, wired port contract (`ImportOrchestrator::import`
//! forwards it unchanged from the underlying `Introspector::extract`), and
//! a future adapter or code path could in principle invoke it. Given that,
//! this module wires `on_warning` for real — [`ImportWizardState::start_import`]'s
//! own `on_warning` parameter is called exactly once per warning the port
//! reports, through the same per-attempt guard every other callback here
//! gets — rather than silently dropping it: the plumbing is cheap, correct,
//! and future-proof, and matches the port's actual contract. What this
//! module deliberately does **not** do is build a per-object warnings list
//! or itemized report: `crate::import_wizard`'s own bridge only accumulates
//! a running count from these calls, and the wizard's result step shows
//! that count as a single summary line — proportionate to a callback that,
//! in practice, is never invoked by any `Introspector` this codebase ships
//! today (per the finding above), not the elaborate warnings-report UI a
//! reachable per-object path might have justified.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use pg_schema_core::connection::DefinitionId;
use pg_schema_core::model::ObjectName;
use pg_schema_core::ports::CancellationHandle;
use pg_schema_core::reverse_engineering::{
    ExtractionPhase, ExtractionProgress, ImportCallbacks, ImportOrchestrator, ImportOutcome,
    ImportWarning, IntrospectionFailure, Introspector,
};
use pg_schema_core::session::SessionRegistry;

/// Why [`ImportWizardState::discover_schemas`]/[`ImportWizardState::start_import`]
/// did not even reach the port — see the module documentation's "Reaching
/// an already-connected session" section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionLookupError {
    /// No live session is currently registered for the requested
    /// [`DefinitionId`] (a race: the connection dropped, or was never
    /// connected, between the wizard's own connection-selection step and
    /// this call).
    NoLiveSession,
}

/// [`ImportWizardState::discover_schemas`]'s success payload: either the
/// non-system schemas the connected role can see, or the "zero visible
/// schemas" exception spec.md's Schema discovery and selection FR names
/// ("insufficient privileges: clear message, import blocked") — folded
/// into this state layer, once, rather than left for every caller
/// (`crate::import_wizard`, and this module's own tests) to re-derive from
/// an empty `Vec` each time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscoverSchemasOutcome {
    /// At least one non-system schema is visible; the wizard proceeds to
    /// schema selection.
    Discovered(Vec<ObjectName>),
    /// Zero non-system schemas are visible — the import is blocked before
    /// it can even start.
    Blocked,
}

/// Which top-level entity array (`docs/reference/model-files.md`) a
/// progress phase concerns, resolved to its own i18n catalog key — this
/// module's own small, pure enumeration, not an error, so it does not
/// belong in `crate::i18n::error_mapping`. Exhaustive: adding a variant to
/// [`ExtractionPhase`] without adding an arm here is a compile error,
/// mirroring `error_mapping`'s own "an error type without a mapped key is
/// a defect" discipline (`docs/standards/logging-errors.md`), applied here
/// to a progress phase rather than a failure.
pub fn extraction_phase_message_key(phase: ExtractionPhase) -> &'static str {
    match phase {
        ExtractionPhase::Sequences => "import-wizard-phase-sequences",
        ExtractionPhase::EnumTypes => "import-wizard-phase-enum-types",
        ExtractionPhase::DomainTypes => "import-wizard-phase-domain-types",
        ExtractionPhase::CompositeTypes => "import-wizard-phase-composite-types",
        ExtractionPhase::Tables => "import-wizard-phase-tables",
        ExtractionPhase::Views => "import-wizard-phase-views",
        ExtractionPhase::MaterializedViews => "import-wizard-phase-materialized-views",
        ExtractionPhase::Functions => "import-wizard-phase-functions",
        ExtractionPhase::Procedures => "import-wizard-phase-procedures",
    }
}

/// Every key [`extraction_phase_message_key`] can produce, one per
/// [`ExtractionPhase`] variant (nine today) — this module's own "Gate
/// coverage" plug-in point for `crates/ui/tests/i18n_completeness_gate.rs`,
/// mirroring `crate::i18n::error_mapping::all_message_keys`'s identical
/// rationale: every real call site threads a *computed* key (the bridge's
/// current-phase property) to `translationBridge.tr(...)` in QML, which is
/// invisible to that gate's two literal-scanning extractors, so this
/// exhaustive enumeration is what the gate test folds in instead of a
/// literal call site.
pub fn all_phase_message_keys() -> impl Iterator<Item = &'static str> {
    [
        ExtractionPhase::Sequences,
        ExtractionPhase::EnumTypes,
        ExtractionPhase::DomainTypes,
        ExtractionPhase::CompositeTypes,
        ExtractionPhase::Tables,
        ExtractionPhase::Views,
        ExtractionPhase::MaterializedViews,
        ExtractionPhase::Functions,
        ExtractionPhase::Procedures,
    ]
    .into_iter()
    .map(extraction_phase_message_key)
}

/// Backs the import wizard bridge QObject
/// (`crate::import_wizard::qobject::ImportWizardBridge`): schema discovery,
/// import orchestration, and session lookup — see the module documentation
/// for the full rationale.
pub struct ImportWizardState {
    introspector: Arc<dyn Introspector>,
    orchestrator: ImportOrchestrator,
    sessions: Arc<SessionRegistry>,
    discover_attempt: Arc<AtomicU64>,
    import_attempt: Arc<AtomicU64>,
    import_in_progress: Arc<AtomicBool>,
}

impl ImportWizardState {
    /// Builds the state over `introspector` (used directly for
    /// `discover_schemas`, and wrapped in a fresh [`ImportOrchestrator`] for
    /// `start_import`) and `sessions` — the *same* [`SessionRegistry`]
    /// instance `crate::view_model::ConnectionOpsState::connect` populates
    /// (module documentation's "Reaching an already-connected session"
    /// section), never a fresh one of this state's own.
    pub fn new(introspector: Arc<dyn Introspector>, sessions: Arc<SessionRegistry>) -> Self {
        let orchestrator = ImportOrchestrator::new(Arc::clone(&introspector));
        Self {
            introspector,
            orchestrator,
            sessions,
            discover_attempt: Arc::new(AtomicU64::new(0)),
            import_attempt: Arc::new(AtomicU64::new(0)),
            import_in_progress: Arc::new(AtomicBool::new(false)),
        }
    }

    /// True from a successfully started `start_import` until that attempt
    /// completes, fails, or is cancelled — spec.md's "editing is locked
    /// while an import/merge is running".
    pub fn is_import_in_progress(&self) -> bool {
        self.import_in_progress.load(Ordering::SeqCst)
    }

    /// Invalidates the current in-flight `discover_schemas` attempt's
    /// result token: a result that arrives after this call is dropped
    /// rather than reaching `on_result` — see the module documentation's
    /// "Per-attempt result tokens" section. Harmless to call with nothing
    /// in flight.
    pub fn invalidate_discover_attempt(&self) {
        self.discover_attempt.fetch_add(1, Ordering::SeqCst);
    }

    /// The `start_import` counterpart of [`Self::invalidate_discover_attempt`]
    /// — see that method's doc and the module documentation's "Per-attempt
    /// result tokens" section. Invalidates `on_progress`/`on_warning`/
    /// `on_complete` uniformly, since all three share one token.
    pub fn invalidate_import_attempt(&self) {
        self.import_attempt.fetch_add(1, Ordering::SeqCst);
        self.import_in_progress.store(false, Ordering::SeqCst);
    }

    /// Lists every non-system schema visible through the live session
    /// registered for `connection_id` (spec.md: "On import start, list all
    /// non-system schemas ... all pre-selected"). Returns immediately with
    /// a handle to cancel the in-flight request, or
    /// [`SessionLookupError::NoLiveSession`] if `connection_id` has no live
    /// session registered right now — see the module documentation's
    /// "Reaching an already-connected session" section for both cases.
    /// `on_result` fires at most once, with [`DiscoverSchemasOutcome::Blocked`]
    /// standing in for the port's own "zero visible schemas" exception
    /// (this state's own doc on that type).
    ///
    /// Logged per docs/standards/logging-errors.md's "user-action
    /// milestones at INFO" obligation, mirroring
    /// `crate::view_model::ConnectionOpsState::connect`'s own choices
    /// exactly: the instrument span closes as soon as this method returns
    /// (the real outcome arrives later, via `on_result`'s own completion
    /// closure, off this span), so — like `connect`'s own completion
    /// closure — that closure repeats `connection_id` explicitly on each
    /// log line rather than relying on the (already closed) span context.
    #[tracing::instrument(
        name = "ui.discover_schemas",
        skip(self, on_result),
        fields(connection_id = connection_id.value())
    )]
    pub fn discover_schemas(
        &self,
        connection_id: DefinitionId,
        on_result: impl FnOnce(Result<DiscoverSchemasOutcome, IntrospectionFailure>) + Send + 'static,
    ) -> Result<Box<dyn CancellationHandle>, SessionLookupError> {
        tracing::info!("discover schemas requested");
        let attempt_token = Arc::clone(&self.discover_attempt);
        let my_attempt = attempt_token.fetch_add(1, Ordering::SeqCst) + 1;
        let introspector = Arc::clone(&self.introspector);

        self.sessions
            .with_session(connection_id, move |session| {
                introspector.discover_schemas(
                    session,
                    Box::new(move |result| {
                        let mapped = result.map(|schemas| {
                            if schemas.is_empty() {
                                DiscoverSchemasOutcome::Blocked
                            } else {
                                DiscoverSchemasOutcome::Discovered(schemas)
                            }
                        });
                        match &mapped {
                            Ok(DiscoverSchemasOutcome::Discovered(schemas)) => tracing::info!(
                                connection_id = connection_id.value(),
                                schema_count = schemas.len(),
                                "discover schemas succeeded"
                            ),
                            Ok(DiscoverSchemasOutcome::Blocked) => tracing::info!(
                                connection_id = connection_id.value(),
                                "discover schemas found zero visible schemas: import blocked"
                            ),
                            Err(failure) => tracing::warn!(
                                connection_id = connection_id.value(),
                                %failure,
                                "discover schemas failed"
                            ),
                        }
                        if attempt_token.load(Ordering::SeqCst) != my_attempt {
                            tracing::info!(
                                connection_id = connection_id.value(),
                                "dropping a stale discover-schemas result superseded by cancel or a newer attempt"
                            );
                            return;
                        }
                        on_result(mapped);
                    }),
                )
            })
            .ok_or_else(|| {
                tracing::warn!(
                    connection_id = connection_id.value(),
                    "discover schemas requested for a connection with no live session"
                );
                SessionLookupError::NoLiveSession
            })
    }

    /// Runs the selection → extraction → assembly → atomic commit pipeline
    /// (`ImportOrchestrator::import`'s own doc) for `schemas` over the live
    /// session registered for `connection_id`. Returns immediately with a
    /// handle to cancel the in-flight operation, or
    /// [`SessionLookupError::NoLiveSession`] under the same precondition
    /// [`Self::discover_schemas`] checks. `on_progress`/`on_warning` may
    /// each fire any number of times; `on_complete` fires at most once,
    /// after every `on_progress`/`on_warning` call it is going to make —
    /// all three share one per-attempt token (module documentation).
    ///
    /// Logged per docs/standards/logging-errors.md's "import ... start and
    /// result (with counts and durations)" obligation, mirroring
    /// [`Self::discover_schemas`]'s own choices (itself mirroring
    /// `crate::view_model::ConnectionOpsState::connect`): the span's
    /// `schema_count` field is the *requested* count, known up front;
    /// `on_complete`'s own log line separately carries the *assembled*
    /// schema count plus the external-reference-notice and warning counts
    /// the standard's own wording calls for — `warning_total` is this
    /// method's own running tally over every `on_warning` call for this
    /// attempt (the port may invoke it any number of times), read back
    /// once `on_complete` fires.
    #[tracing::instrument(
        name = "ui.start_import",
        skip(self, schemas, on_progress, on_warning, on_complete),
        fields(connection_id = connection_id.value(), schema_count = schemas.len())
    )]
    pub fn start_import(
        &self,
        connection_id: DefinitionId,
        schemas: Vec<ObjectName>,
        on_progress: impl Fn(ExtractionProgress) + Send + 'static,
        on_warning: impl Fn(ImportWarning) + Send + 'static,
        on_complete: impl FnOnce(Result<ImportOutcome, IntrospectionFailure>) + Send + 'static,
    ) -> Result<Box<dyn CancellationHandle>, SessionLookupError> {
        tracing::info!("import requested");
        let attempt_token = Arc::clone(&self.import_attempt);
        let my_attempt = attempt_token.fetch_add(1, Ordering::SeqCst) + 1;
        let progress_token = Arc::clone(&attempt_token);
        let warning_token = Arc::clone(&attempt_token);
        let complete_token = Arc::clone(&attempt_token);

        let warning_total = Arc::new(AtomicU32::new(0));
        let warning_total_for_warning = Arc::clone(&warning_total);
        let warning_total_for_complete = Arc::clone(&warning_total);
        let in_progress = Arc::clone(&self.import_in_progress);

        let callbacks = ImportCallbacks {
            on_progress: Box::new(move |progress| {
                if progress_token.load(Ordering::SeqCst) != my_attempt {
                    return;
                }
                on_progress(progress);
            }),
            on_warning: Box::new(move |warning| {
                warning_total_for_warning.fetch_add(1, Ordering::SeqCst);
                if warning_token.load(Ordering::SeqCst) != my_attempt {
                    return;
                }
                on_warning(warning);
            }),
            on_complete: Box::new(move |result| {
                match &result {
                    Ok(outcome) => tracing::info!(
                        connection_id = connection_id.value(),
                        schema_count = outcome.schemas().len(),
                        external_reference_notice_count =
                            outcome.external_reference_notices().len(),
                        warning_count = warning_total_for_complete.load(Ordering::SeqCst),
                        "import succeeded"
                    ),
                    Err(failure) => tracing::warn!(
                        connection_id = connection_id.value(),
                        %failure,
                        "import failed"
                    ),
                }
                if complete_token.load(Ordering::SeqCst) != my_attempt {
                    tracing::info!(
                        connection_id = connection_id.value(),
                        "dropping a stale import result superseded by cancel or a newer attempt"
                    );
                    return;
                }
                in_progress.store(false, Ordering::SeqCst);
                on_complete(result);
            }),
        };

        self.sessions
            .with_session(connection_id, |session| {
                self.import_in_progress.store(true, Ordering::SeqCst);
                self.orchestrator.import(session, &schemas, callbacks)
            })
            .ok_or_else(|| {
                tracing::warn!(
                    connection_id = connection_id.value(),
                    "import requested for a connection with no live session"
                );
                SessionLookupError::NoLiveSession
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicBool;

    use pg_schema_core::connection::{
        ConnectionDefinition, ConnectionName, DatabaseName, Host, Port, TlsMode, Username,
    };
    use pg_schema_core::ports::{
        DbGateway, DbSession, DisconnectNotice, Secret, SessionOutcomeCallback, TestOutcomeCallback,
    };
    use pg_schema_core::reverse_engineering::{ExtractionCallbacks, ExtractionOutcome};

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    // --- A minimal DbSession/DbGateway pair, only enough to register a
    // fake session in a real SessionRegistry (mirrors
    // `crate::view_model`'s own test-local `FakeSession`/`FakeDbGateway` —
    // duplicated rather than shared, the same call every sibling test
    // module in this crate already makes: `pg_schema_core::ports::fakes`/
    // `pg_schema_core::reverse_engineering::fakes` are both `pub(crate)`
    // to that crate, unreachable from here).

    struct FakeSession;

    impl DbSession for FakeSession {
        fn on_unsolicited_disconnect(&self, _listener: DisconnectNotice) {}
    }

    #[derive(Default)]
    struct FakeDbGateway {
        disconnect_calls: AtomicU32,
    }

    impl DbGateway for FakeDbGateway {
        fn test_connection(
            &self,
            _definition: &ConnectionDefinition,
            _credential: Option<Secret>,
            _on_complete: TestOutcomeCallback,
        ) -> Box<dyn CancellationHandle> {
            unimplemented!(
                "never exercised: SessionRegistry::connect takes an already-open session directly"
            )
        }

        fn open_session(
            &self,
            _definition: &ConnectionDefinition,
            _credential: Option<Secret>,
            _on_complete: SessionOutcomeCallback,
        ) -> Box<dyn CancellationHandle> {
            unimplemented!(
                "never exercised: SessionRegistry::connect takes an already-open session directly"
            )
        }

        fn disconnect(&self, _session: Box<dyn DbSession>) {
            self.disconnect_calls.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn definition(name: &str) -> ConnectionDefinition {
        ConnectionDefinition::new(
            ConnectionName::new(name).unwrap(),
            Host::new("db.example.com").unwrap(),
            Port::new(5432).unwrap(),
            DatabaseName::new("app").unwrap(),
            Username::new("alice").unwrap(),
            TlsMode::VerifyFull,
        )
    }

    /// Builds a real `SessionRegistry` with exactly one live session
    /// registered for `id` — `definition`'s own fields are never read by
    /// anything in these tests (`SessionRegistry::connect` never consults
    /// the gateway to open one; it takes the already-open session
    /// directly), so a single fixed definition name is enough regardless
    /// of `id`.
    fn registry_with_connected_session(id: DefinitionId) -> Arc<SessionRegistry> {
        let _ = definition("prod"); // documents what a real caller would have on hand
        let gateway: Arc<dyn DbGateway> = Arc::new(FakeDbGateway::default());
        let registry = Arc::new(SessionRegistry::new(gateway));
        registry
            .connect(id, Box::new(FakeSession), Box::new(|| {}))
            .unwrap();
        registry
    }

    fn empty_registry() -> Arc<SessionRegistry> {
        let gateway: Arc<dyn DbGateway> = Arc::new(FakeDbGateway::default());
        Arc::new(SessionRegistry::new(gateway))
    }

    // --- A minimal, single-script fake Introspector — enough to exercise
    // ImportWizardState's own plumbing (session lookup, attempt tokens,
    // Blocked mapping), not a general-purpose scripting double.

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Delivery {
        Immediate,
        Deferred,
    }

    struct PendingDiscover {
        cancelled: Arc<AtomicBool>,
        outcome: Result<Vec<ObjectName>, IntrospectionFailure>,
        callback: pg_schema_core::reverse_engineering::SchemaDiscoveryCallback,
    }

    struct PendingExtract {
        cancelled: Arc<AtomicBool>,
        progress: Vec<ExtractionProgress>,
        warnings: Vec<ImportWarning>,
        outcome: Result<ExtractionOutcome, IntrospectionFailure>,
        callbacks: ExtractionCallbacks,
    }

    struct FakeCancellationHandle {
        cancelled: Arc<AtomicBool>,
    }

    impl CancellationHandle for FakeCancellationHandle {
        fn cancel(&self) {
            self.cancelled.store(true, Ordering::SeqCst);
        }

        fn is_cancelled(&self) -> bool {
            self.cancelled.load(Ordering::SeqCst)
        }
    }

    #[derive(Default)]
    struct FakeIntrospector {
        discover_outcome: Mutex<Option<Result<Vec<ObjectName>, IntrospectionFailure>>>,
        discover_delivery: Mutex<Option<Delivery>>,
        pending_discover: Mutex<Option<PendingDiscover>>,
        discover_calls: AtomicU32,

        extract_progress: Mutex<Vec<ExtractionProgress>>,
        extract_warnings: Mutex<Vec<ImportWarning>>,
        extract_outcome: Mutex<Option<Result<ExtractionOutcome, IntrospectionFailure>>>,
        extract_delivery: Mutex<Option<Delivery>>,
        pending_extract: Mutex<Option<PendingExtract>>,
        extract_calls: AtomicU32,
    }

    impl FakeIntrospector {
        fn script_discover(
            &self,
            outcome: Result<Vec<ObjectName>, IntrospectionFailure>,
            delivery: Delivery,
        ) {
            *self.discover_outcome.lock().unwrap() = Some(outcome);
            *self.discover_delivery.lock().unwrap() = Some(delivery);
        }

        fn script_extract(
            &self,
            progress: Vec<ExtractionProgress>,
            warnings: Vec<ImportWarning>,
            outcome: Result<ExtractionOutcome, IntrospectionFailure>,
            delivery: Delivery,
        ) {
            *self.extract_progress.lock().unwrap() = progress;
            *self.extract_warnings.lock().unwrap() = warnings;
            *self.extract_outcome.lock().unwrap() = Some(outcome);
            *self.extract_delivery.lock().unwrap() = Some(delivery);
        }

        /// Delivers the pending deferred `discover_schemas` result, if any
        /// and not cancelled.
        fn drain_discover(&self) {
            if let Some(pending) = self.pending_discover.lock().unwrap().take()
                && !pending.cancelled.load(Ordering::SeqCst)
            {
                (pending.callback)(pending.outcome);
            }
        }

        /// Delivers the pending deferred `extract` progress/warnings/outcome,
        /// if any and not cancelled — see `drain_discover`'s doc.
        fn drain_extract(&self) {
            if let Some(pending) = self.pending_extract.lock().unwrap().take()
                && !pending.cancelled.load(Ordering::SeqCst)
            {
                for event in pending.progress {
                    (pending.callbacks.on_progress)(event);
                }
                for warning in pending.warnings {
                    (pending.callbacks.on_warning)(warning);
                }
                (pending.callbacks.on_complete)(pending.outcome);
            }
        }

        fn discover_call_count(&self) -> u32 {
            self.discover_calls.load(Ordering::SeqCst)
        }

        fn extract_call_count(&self) -> u32 {
            self.extract_calls.load(Ordering::SeqCst)
        }
    }

    impl Introspector for FakeIntrospector {
        fn discover_schemas(
            &self,
            _session: &dyn DbSession,
            on_complete: pg_schema_core::reverse_engineering::SchemaDiscoveryCallback,
        ) -> Box<dyn CancellationHandle> {
            self.discover_calls.fetch_add(1, Ordering::SeqCst);
            let outcome = self
                .discover_outcome
                .lock()
                .unwrap()
                .clone()
                .expect("script_discover must be called before discover_schemas");
            let delivery = self
                .discover_delivery
                .lock()
                .unwrap()
                .expect("script_discover must be called before discover_schemas");
            let cancelled = Arc::new(AtomicBool::new(false));
            match delivery {
                Delivery::Immediate => on_complete(outcome),
                Delivery::Deferred => {
                    *self.pending_discover.lock().unwrap() = Some(PendingDiscover {
                        cancelled: Arc::clone(&cancelled),
                        outcome,
                        callback: on_complete,
                    });
                }
            }
            Box::new(FakeCancellationHandle { cancelled })
        }

        fn extract(
            &self,
            _session: &dyn DbSession,
            _schemas: &[ObjectName],
            callbacks: ExtractionCallbacks,
        ) -> Box<dyn CancellationHandle> {
            self.extract_calls.fetch_add(1, Ordering::SeqCst);
            let progress = self.extract_progress.lock().unwrap().clone();
            let warnings = self.extract_warnings.lock().unwrap().clone();
            let outcome = self
                .extract_outcome
                .lock()
                .unwrap()
                .clone()
                .expect("script_extract must be called before extract");
            let delivery = self
                .extract_delivery
                .lock()
                .unwrap()
                .expect("script_extract must be called before extract");
            let cancelled = Arc::new(AtomicBool::new(false));
            match delivery {
                Delivery::Immediate => {
                    for event in progress {
                        (callbacks.on_progress)(event);
                    }
                    for warning in warnings {
                        (callbacks.on_warning)(warning);
                    }
                    (callbacks.on_complete)(outcome);
                }
                Delivery::Deferred => {
                    *self.pending_extract.lock().unwrap() = Some(PendingExtract {
                        cancelled: Arc::clone(&cancelled),
                        progress,
                        warnings,
                        outcome,
                        callbacks,
                    });
                }
            }
            Box::new(FakeCancellationHandle { cancelled })
        }
    }

    fn state_with(
        introspector: Arc<FakeIntrospector>,
        sessions: Arc<SessionRegistry>,
    ) -> ImportWizardState {
        ImportWizardState::new(introspector as Arc<dyn Introspector>, sessions)
    }

    // --- discover_schemas ---------------------------------------------

    #[test]
    fn discover_schemas_reports_the_scripted_schemas() {
        let id = DefinitionId::new(1);
        let introspector = Arc::new(FakeIntrospector::default());
        introspector.script_discover(Ok(vec![name("hr"), name("sales")]), Delivery::Immediate);
        let state = state_with(
            Arc::clone(&introspector),
            registry_with_connected_session(id),
        );
        let result = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&result);

        let _handle = state
            .discover_schemas(id, move |outcome| *slot.lock().unwrap() = Some(outcome))
            .unwrap();

        assert_eq!(
            *result.lock().unwrap(),
            Some(Ok(DiscoverSchemasOutcome::Discovered(vec![
                name("hr"),
                name("sales")
            ])))
        );
        assert_eq!(introspector.discover_call_count(), 1);
    }

    #[test]
    fn discover_schemas_maps_an_empty_list_to_blocked() {
        let id = DefinitionId::new(1);
        let introspector = Arc::new(FakeIntrospector::default());
        introspector.script_discover(Ok(vec![]), Delivery::Immediate);
        let state = state_with(
            Arc::clone(&introspector),
            registry_with_connected_session(id),
        );
        let result = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&result);

        let _handle = state
            .discover_schemas(id, move |outcome| *slot.lock().unwrap() = Some(outcome))
            .unwrap();

        assert_eq!(
            *result.lock().unwrap(),
            Some(Ok(DiscoverSchemasOutcome::Blocked))
        );
    }

    #[test]
    fn discover_schemas_reports_a_connection_lost_failure_unchanged() {
        let id = DefinitionId::new(1);
        let introspector = Arc::new(FakeIntrospector::default());
        introspector.script_discover(
            Err(IntrospectionFailure::ConnectionLost),
            Delivery::Immediate,
        );
        let state = state_with(
            Arc::clone(&introspector),
            registry_with_connected_session(id),
        );
        let result = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&result);

        let _handle = state
            .discover_schemas(id, move |outcome| *slot.lock().unwrap() = Some(outcome))
            .unwrap();

        assert_eq!(
            *result.lock().unwrap(),
            Some(Err(IntrospectionFailure::ConnectionLost))
        );
    }

    #[test]
    fn discover_schemas_fails_fast_with_no_live_session_and_never_reaches_the_port() {
        let id = DefinitionId::new(1);
        let introspector = Arc::new(FakeIntrospector::default());
        let state = state_with(Arc::clone(&introspector), empty_registry());

        let result = state.discover_schemas(id, |_outcome| {
            panic!("on_result must never be called when there is no live session")
        });

        assert_eq!(result.err(), Some(SessionLookupError::NoLiveSession));
        assert_eq!(introspector.discover_call_count(), 0);
    }

    #[test]
    fn cancelling_discover_schemas_suppresses_a_late_result() {
        let id = DefinitionId::new(1);
        let introspector = Arc::new(FakeIntrospector::default());
        introspector.script_discover(Ok(vec![name("hr")]), Delivery::Deferred);
        let state = state_with(
            Arc::clone(&introspector),
            registry_with_connected_session(id),
        );
        let result = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&result);

        let _handle = state
            .discover_schemas(id, move |outcome| *slot.lock().unwrap() = Some(outcome))
            .unwrap();
        state.invalidate_discover_attempt();
        introspector.drain_discover();

        assert_eq!(
            *result.lock().unwrap(),
            None,
            "a result delivered after cancellation must never reach on_result"
        );
    }

    #[test]
    fn a_second_discover_schemas_attempt_suppresses_the_first_ones_late_result() {
        let id = DefinitionId::new(1);
        let introspector = Arc::new(FakeIntrospector::default());
        introspector.script_discover(Ok(vec![name("first")]), Delivery::Deferred);
        let state = state_with(
            Arc::clone(&introspector),
            registry_with_connected_session(id),
        );
        let first_result = Arc::new(Mutex::new(None));
        let first_slot = Arc::clone(&first_result);
        let _first_handle = state
            .discover_schemas(id, move |outcome| {
                *first_slot.lock().unwrap() = Some(outcome)
            })
            .unwrap();

        introspector.script_discover(Ok(vec![name("second")]), Delivery::Immediate);
        let second_result = Arc::new(Mutex::new(None));
        let second_slot = Arc::clone(&second_result);
        let _second_handle = state
            .discover_schemas(id, move |outcome| {
                *second_slot.lock().unwrap() = Some(outcome)
            })
            .unwrap();
        introspector.drain_discover();

        assert_eq!(
            *first_result.lock().unwrap(),
            None,
            "the superseded first attempt's late result must never reach its own on_result"
        );
        assert_eq!(
            *second_result.lock().unwrap(),
            Some(Ok(DiscoverSchemasOutcome::Discovered(vec![name("second")])))
        );
    }

    // --- start_import ---------------------------------------------------

    #[test]
    fn start_import_reports_the_scripted_progress_and_outcome() {
        let id = DefinitionId::new(1);
        let introspector = Arc::new(FakeIntrospector::default());
        introspector.script_extract(
            vec![
                ExtractionProgress::PhaseStarted(ExtractionPhase::Tables),
                ExtractionProgress::PhaseCompleted {
                    phase: ExtractionPhase::Tables,
                    object_count: 3,
                },
            ],
            vec![],
            Ok(ExtractionOutcome::default()),
            Delivery::Immediate,
        );
        let state = state_with(
            Arc::clone(&introspector),
            registry_with_connected_session(id),
        );
        let progress_events = Arc::new(Mutex::new(Vec::new()));
        let progress_slot = Arc::clone(&progress_events);
        let complete_result = Arc::new(Mutex::new(None));
        let complete_slot = Arc::clone(&complete_result);

        let _handle = state
            .start_import(
                id,
                vec![name("hr")],
                move |progress| progress_slot.lock().unwrap().push(progress),
                |_warning| panic!("no warning was scripted"),
                move |result| *complete_slot.lock().unwrap() = Some(result),
            )
            .unwrap();

        assert_eq!(progress_events.lock().unwrap().len(), 2);
        assert!(complete_result.lock().unwrap().as_ref().unwrap().is_ok());
        assert_eq!(introspector.extract_call_count(), 1);
    }

    #[test]
    fn start_import_reports_every_scripted_warning() {
        let id = DefinitionId::new(1);
        let introspector = Arc::new(FakeIntrospector::default());
        introspector.script_extract(
            vec![],
            vec![
                ImportWarning::TransientRetryExhausted {
                    phase: ExtractionPhase::Views,
                    qualified_name: "sales.v_flaky".to_string(),
                },
                ImportWarning::PrivilegeDenied {
                    phase: ExtractionPhase::Tables,
                    qualified_name: "sales.secret".to_string(),
                },
            ],
            Ok(ExtractionOutcome::default()),
            Delivery::Immediate,
        );
        let state = state_with(
            Arc::clone(&introspector),
            registry_with_connected_session(id),
        );
        let warning_count = Arc::new(Mutex::new(0));
        let warning_slot = Arc::clone(&warning_count);

        let _handle = state
            .start_import(
                id,
                vec![name("sales")],
                |_progress| {},
                move |_warning| *warning_slot.lock().unwrap() += 1,
                |_result| {},
            )
            .unwrap();

        assert_eq!(*warning_count.lock().unwrap(), 2);
    }

    #[test]
    fn start_import_reports_the_assembled_schemas_on_success() {
        let id = DefinitionId::new(1);
        let introspector = Arc::new(FakeIntrospector::default());
        introspector.script_extract(
            vec![],
            vec![],
            Ok(ExtractionOutcome::default()),
            Delivery::Immediate,
        );
        let state = state_with(
            Arc::clone(&introspector),
            registry_with_connected_session(id),
        );
        let complete_result = Arc::new(Mutex::new(None));
        let complete_slot = Arc::clone(&complete_result);

        let _handle = state
            .start_import(
                id,
                vec![],
                |_progress| {},
                |_warning| {},
                move |result| *complete_slot.lock().unwrap() = Some(result),
            )
            .unwrap();

        let outcome = complete_result.lock().unwrap().take().unwrap().unwrap();
        assert!(outcome.schemas().is_empty());
        assert!(outcome.external_reference_notices().is_empty());
    }

    #[test]
    fn start_import_reports_a_connection_lost_failure_unchanged() {
        let id = DefinitionId::new(1);
        let introspector = Arc::new(FakeIntrospector::default());
        introspector.script_extract(
            vec![],
            vec![],
            Err(IntrospectionFailure::ConnectionLost),
            Delivery::Immediate,
        );
        let state = state_with(
            Arc::clone(&introspector),
            registry_with_connected_session(id),
        );
        let complete_result = Arc::new(Mutex::new(None));
        let complete_slot = Arc::clone(&complete_result);

        let _handle = state
            .start_import(
                id,
                vec![],
                |_progress| {},
                |_warning| {},
                move |result| *complete_slot.lock().unwrap() = Some(result),
            )
            .unwrap();

        assert_eq!(
            *complete_result.lock().unwrap(),
            Some(Err(IntrospectionFailure::ConnectionLost))
        );
    }

    #[test]
    fn start_import_fails_fast_with_no_live_session_and_never_reaches_the_port() {
        let id = DefinitionId::new(1);
        let introspector = Arc::new(FakeIntrospector::default());
        let state = state_with(Arc::clone(&introspector), empty_registry());

        let result = state.start_import(
            id,
            vec![name("hr")],
            |_progress| panic!("on_progress must never be called with no live session"),
            |_warning| panic!("on_warning must never be called with no live session"),
            |_result| panic!("on_complete must never be called with no live session"),
        );

        assert_eq!(result.err(), Some(SessionLookupError::NoLiveSession));
        assert_eq!(introspector.extract_call_count(), 0);
        assert!(
            !state.is_import_in_progress(),
            "a start that never left the Qt thread must not lock editing"
        );
    }

    #[test]
    fn import_in_progress_is_true_while_extract_is_in_flight_and_false_after_complete() {
        let id = DefinitionId::new(1);
        let introspector = Arc::new(FakeIntrospector::default());
        introspector.script_extract(
            vec![],
            vec![],
            Ok(ExtractionOutcome::default()),
            Delivery::Deferred,
        );
        let state = state_with(
            Arc::clone(&introspector),
            registry_with_connected_session(id),
        );

        let _handle = state
            .start_import(
                id,
                vec![name("hr")],
                |_progress| {},
                |_warning| {},
                |_result| {},
            )
            .unwrap();

        assert!(
            state.is_import_in_progress(),
            "editing must stay locked until the import completes"
        );
        introspector.drain_extract();
        assert!(
            !state.is_import_in_progress(),
            "a successful complete must unlock editing"
        );
    }

    #[test]
    fn import_in_progress_is_false_after_a_failed_import() {
        let id = DefinitionId::new(1);
        let introspector = Arc::new(FakeIntrospector::default());
        introspector.script_extract(
            vec![],
            vec![],
            Err(IntrospectionFailure::ConnectionLost),
            Delivery::Deferred,
        );
        let state = state_with(
            Arc::clone(&introspector),
            registry_with_connected_session(id),
        );

        let _handle = state
            .start_import(
                id,
                vec![name("hr")],
                |_progress| {},
                |_warning| {},
                |_result| {},
            )
            .unwrap();
        assert!(state.is_import_in_progress());
        introspector.drain_extract();
        assert!(
            !state.is_import_in_progress(),
            "a failed import must unlock editing"
        );
    }

    #[test]
    fn cancelling_start_import_clears_import_in_progress() {
        let id = DefinitionId::new(1);
        let introspector = Arc::new(FakeIntrospector::default());
        introspector.script_extract(
            vec![],
            vec![],
            Ok(ExtractionOutcome::default()),
            Delivery::Deferred,
        );
        let state = state_with(
            Arc::clone(&introspector),
            registry_with_connected_session(id),
        );

        let _handle = state
            .start_import(
                id,
                vec![name("hr")],
                |_progress| {},
                |_warning| {},
                |_result| {},
            )
            .unwrap();
        assert!(state.is_import_in_progress());
        state.invalidate_import_attempt();
        assert!(!state.is_import_in_progress());
    }

    #[test]
    fn cancelling_start_import_suppresses_late_progress_warnings_and_completion() {
        let id = DefinitionId::new(1);
        let introspector = Arc::new(FakeIntrospector::default());
        introspector.script_extract(
            vec![ExtractionProgress::PhaseStarted(ExtractionPhase::Tables)],
            vec![ImportWarning::TransientRetryExhausted {
                phase: ExtractionPhase::Tables,
                qualified_name: "sales.orders".to_string(),
            }],
            Ok(ExtractionOutcome::default()),
            Delivery::Deferred,
        );
        let state = state_with(
            Arc::clone(&introspector),
            registry_with_connected_session(id),
        );

        let _handle = state
            .start_import(
                id,
                vec![name("sales")],
                |_progress| panic!("progress must never reach a cancelled attempt"),
                |_warning| panic!("a warning must never reach a cancelled attempt"),
                |_result| panic!("completion must never reach a cancelled attempt"),
            )
            .unwrap();
        state.invalidate_import_attempt();
        introspector.drain_extract();
        // No panic above is the assertion: every callback was suppressed.
    }

    // --- extraction_phase_message_key / all_phase_message_keys ---------

    #[test]
    fn extraction_phase_message_key_covers_every_phase_with_a_distinct_key() {
        let keys: std::collections::BTreeSet<&str> = all_phase_message_keys().collect();
        assert_eq!(keys.len(), 9, "nine phases, nine distinct keys");
        assert_eq!(
            extraction_phase_message_key(ExtractionPhase::Tables),
            "import-wizard-phase-tables"
        );
        assert_eq!(
            extraction_phase_message_key(ExtractionPhase::Procedures),
            "import-wizard-phase-procedures"
        );
    }
}
