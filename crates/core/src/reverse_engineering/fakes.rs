//! [`FakeIntrospector`]: an in-memory [`Introspector`] test double,
//! mirroring `crate::ports::fakes::FakeDbGateway`'s scripted/
//! deferred/cancellable shape (that module's own docs) so a caller can
//! script the outcome of one call to `discover_schemas`/`extract`,
//! choose whether it fires immediately or waits for an explicit drain,
//! and observe cancellation before it fires. Colocated with
//! `crate::reverse_engineering` and `#[cfg(test)]`-gated the same way
//! `crate::ports::fakes` is (docs/standards/TESTING.md: unit tests
//! colocated with the code under test) — this whole module compiles into
//! no release artifact. Built at this task (6) for
//! `specs/reverse-engineering/tasks.md` task 7's orchestration-service
//! tests to script against, the same way `FakeDbGateway` was built ahead
//! of the tasks that consume it (`crate::ports::fakes`'s own module
//! docs).
//!
//! `Delivery` itself is reused from `crate::ports::fakes` rather than
//! redeclared: it is `pub(crate)`, so reachable crate-wide, and its two
//! variants (`Immediate`/`Deferred`) mean exactly the same thing here as
//! there.

use super::introspector::{
    ExtractionCallbacks, ExtractionOutcome, ExtractionProgress, ImportWarning,
    IntrospectionFailure, Introspector, SchemaDiscoveryCallback,
};
use crate::model::ObjectName;
use crate::ports::fakes::Delivery;
use crate::ports::{CancellationHandle, DbSession};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The `CancellationHandle` returned by `FakeIntrospector`'s operations
/// — the same shape as `crate::ports::fakes`'s own (private there, so
/// redeclared here rather than shared; two trivial method bodies, no
/// behavior worth a cross-module dependency for).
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

/// One `discover_schemas` call held back by a `Deferred` delivery.
struct PendingDiscovery {
    cancelled: Arc<AtomicBool>,
    outcome: Result<Vec<ObjectName>, IntrospectionFailure>,
    callback: SchemaDiscoveryCallback,
}

/// What `discover_schemas` was scripted to report, plus how (module docs
/// above) — factored into its own alias, per clippy's `type_complexity`,
/// rather than inlined at its one call site.
type ScriptedDiscovery = (Result<Vec<ObjectName>, IntrospectionFailure>, Delivery);

/// What `extract` was scripted to report, plus how (module docs above) —
/// factored into its own alias for the same reason as
/// [`ScriptedDiscovery`].
type ScriptedExtractionScript = (
    Vec<ExtractionProgress>,
    Vec<ImportWarning>,
    Result<ExtractionOutcome, IntrospectionFailure>,
    Delivery,
);

/// What one `extract` call was scripted to report: the progress events
/// and warnings to replay, in order, before the final outcome.
struct ScriptedExtraction {
    progress: Vec<ExtractionProgress>,
    warnings: Vec<ImportWarning>,
    outcome: Result<ExtractionOutcome, IntrospectionFailure>,
}

/// One `extract` call held back by a `Deferred` delivery.
struct PendingExtraction {
    cancelled: Arc<AtomicBool>,
    scripted: ScriptedExtraction,
    callbacks: ExtractionCallbacks,
}

/// Replays a scripted extraction through `callbacks`, in the fixed order
/// [`Introspector::extract`]'s own contract promises: every progress
/// event, then every warning, then the single final outcome.
fn deliver_extraction(scripted: ScriptedExtraction, callbacks: ExtractionCallbacks) {
    for event in scripted.progress {
        (callbacks.on_progress)(event);
    }
    for warning in scripted.warnings {
        (callbacks.on_warning)(warning);
    }
    (callbacks.on_complete)(scripted.outcome);
}

/// An in-memory `Introspector`: one scriptable outcome per operation
/// kind (module docs above), reused across calls until re-scripted —
/// there is no per-call key to script against, unlike
/// `FakeDbGateway::script_test_connection`'s per-definition-name
/// scripting, since neither `Introspector` operation takes anything
/// that would serve as one.
#[derive(Default)]
pub(crate) struct FakeIntrospector {
    scripted_discovery: Mutex<Option<ScriptedDiscovery>>,
    pending_discovery: Mutex<Vec<PendingDiscovery>>,
    scripted_extraction: Mutex<Option<ScriptedExtractionScript>>,
    pending_extraction: Mutex<Vec<PendingExtraction>>,
}

impl FakeIntrospector {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Scripts the outcome `discover_schemas` reports on its next call
    /// (and every call after, until re-scripted).
    pub(crate) fn script_discover_schemas(
        &self,
        outcome: Result<Vec<ObjectName>, IntrospectionFailure>,
        delivery: Delivery,
    ) {
        *self.scripted_discovery.lock().unwrap() = Some((outcome, delivery));
    }

    /// Scripts what `extract` reports on its next call: `progress` and
    /// `warnings` replayed in order, then `outcome` delivered once.
    pub(crate) fn script_extract(
        &self,
        progress: Vec<ExtractionProgress>,
        warnings: Vec<ImportWarning>,
        outcome: Result<ExtractionOutcome, IntrospectionFailure>,
        delivery: Delivery,
    ) {
        *self.scripted_extraction.lock().unwrap() = Some((progress, warnings, outcome, delivery));
    }

    /// Delivers every pending deferred call (both operation kinds),
    /// skipping any whose handle was cancelled first — mirrors
    /// `crate::ports::fakes::Scriptable::drain`.
    pub(crate) fn drain_pending(&self) {
        let due: Vec<PendingDiscovery> = self.pending_discovery.lock().unwrap().drain(..).collect();
        for pending in due {
            if !pending.cancelled.load(Ordering::SeqCst) {
                (pending.callback)(pending.outcome);
            }
        }

        let due: Vec<PendingExtraction> =
            self.pending_extraction.lock().unwrap().drain(..).collect();
        for pending in due {
            if !pending.cancelled.load(Ordering::SeqCst) {
                deliver_extraction(pending.scripted, pending.callbacks);
            }
        }
    }
}

impl Introspector for FakeIntrospector {
    fn discover_schemas(
        &self,
        _session: &dyn DbSession,
        on_complete: SchemaDiscoveryCallback,
    ) -> Box<dyn CancellationHandle> {
        let (outcome, delivery) = self
            .scripted_discovery
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| panic!("no outcome scripted for discover_schemas"));
        let cancelled = Arc::new(AtomicBool::new(false));
        match delivery {
            Delivery::Immediate => on_complete(outcome),
            Delivery::Deferred => self
                .pending_discovery
                .lock()
                .unwrap()
                .push(PendingDiscovery {
                    cancelled: Arc::clone(&cancelled),
                    outcome,
                    callback: on_complete,
                }),
        }
        Box::new(FakeCancellationHandle { cancelled })
    }

    fn extract(
        &self,
        _session: &dyn DbSession,
        _schemas: &[ObjectName],
        callbacks: ExtractionCallbacks,
    ) -> Box<dyn CancellationHandle> {
        let (progress, warnings, outcome, delivery) = self
            .scripted_extraction
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| panic!("no outcome scripted for extract"));
        let scripted = ScriptedExtraction {
            progress,
            warnings,
            outcome,
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        match delivery {
            Delivery::Immediate => deliver_extraction(scripted, callbacks),
            Delivery::Deferred => self
                .pending_extraction
                .lock()
                .unwrap()
                .push(PendingExtraction {
                    cancelled: Arc::clone(&cancelled),
                    scripted,
                    callbacks,
                }),
        }
        Box::new(FakeCancellationHandle { cancelled })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reverse_engineering::ExtractionPhase;
    use std::sync::{Arc, Mutex};

    /// A minimal `DbSession` for tests that need one to hand to
    /// `Introspector`'s methods but never inspect it — this fake never
    /// reads catalog data for real, so it makes no use of the session
    /// beyond satisfying the trait's `on_unsolicited_disconnect` slot.
    struct NullSession;

    impl DbSession for NullSession {
        fn on_unsolicited_disconnect(&self, _listener: crate::ports::DisconnectNotice) {}
    }

    /// The three captured-outcome handles [`extraction_callbacks`] hands
    /// back alongside the [`ExtractionCallbacks`] that feed them —
    /// factored into its own alias, per clippy's `type_complexity`.
    type CapturedExtraction = (
        Arc<Mutex<Vec<ExtractionProgress>>>,
        Arc<Mutex<Vec<ImportWarning>>>,
        Arc<Mutex<Option<Result<ExtractionOutcome, IntrospectionFailure>>>>,
        ExtractionCallbacks,
    );

    fn extraction_callbacks() -> CapturedExtraction {
        let progress = Arc::new(Mutex::new(Vec::new()));
        let warnings = Arc::new(Mutex::new(Vec::new()));
        let outcome = Arc::new(Mutex::new(None));

        let progress_for_closure = Arc::clone(&progress);
        let warnings_for_closure = Arc::clone(&warnings);
        let outcome_for_closure = Arc::clone(&outcome);

        let callbacks = ExtractionCallbacks {
            on_progress: Box::new(move |event| progress_for_closure.lock().unwrap().push(event)),
            on_warning: Box::new(move |warning| warnings_for_closure.lock().unwrap().push(warning)),
            on_complete: Box::new(move |result| {
                *outcome_for_closure.lock().unwrap() = Some(result)
            }),
        };

        (progress, warnings, outcome, callbacks)
    }

    #[test]
    fn discover_schemas_delivers_the_scripted_success_immediately() {
        let introspector = FakeIntrospector::new();
        introspector.script_discover_schemas(
            Ok(vec![
                ObjectName::new("hr").unwrap(),
                ObjectName::new("sales").unwrap(),
            ]),
            Delivery::Immediate,
        );
        let result = Arc::new(Mutex::new(None));
        let result_for_closure = Arc::clone(&result);

        let _handle = introspector.discover_schemas(
            &NullSession,
            Box::new(move |outcome| *result_for_closure.lock().unwrap() = Some(outcome)),
        );

        let names: Vec<String> = result
            .lock()
            .unwrap()
            .take()
            .unwrap()
            .unwrap()
            .iter()
            .map(|n| n.as_str().to_string())
            .collect();
        assert_eq!(names, vec!["hr".to_string(), "sales".to_string()]);
    }

    #[test]
    fn discover_schemas_delivers_the_scripted_failure() {
        let introspector = FakeIntrospector::new();
        introspector.script_discover_schemas(
            Err(IntrospectionFailure::ConnectionLost),
            Delivery::Immediate,
        );
        let result = Arc::new(Mutex::new(None));
        let result_for_closure = Arc::clone(&result);

        let _handle = introspector.discover_schemas(
            &NullSession,
            Box::new(move |outcome| *result_for_closure.lock().unwrap() = Some(outcome)),
        );

        assert_eq!(
            result.lock().unwrap().take(),
            Some(Err(IntrospectionFailure::ConnectionLost))
        );
    }

    #[test]
    fn cancelling_a_deferred_discover_schemas_before_drain_prevents_delivery() {
        let introspector = FakeIntrospector::new();
        introspector.script_discover_schemas(Ok(vec![]), Delivery::Deferred);
        let result = Arc::new(Mutex::new(None));
        let result_for_closure = Arc::clone(&result);

        let handle = introspector.discover_schemas(
            &NullSession,
            Box::new(move |outcome| *result_for_closure.lock().unwrap() = Some(outcome)),
        );
        handle.cancel();
        introspector.drain_pending();

        assert!(handle.is_cancelled());
        assert!(
            result.lock().unwrap().is_none(),
            "a cancelled operation must never invoke its callback"
        );
    }

    #[test]
    fn extract_replays_progress_then_warnings_then_the_final_outcome() {
        let introspector = FakeIntrospector::new();
        let progress_events = vec![
            ExtractionProgress::PhaseStarted(ExtractionPhase::Tables),
            ExtractionProgress::PhaseCompleted {
                phase: ExtractionPhase::Tables,
                object_count: 3,
            },
        ];
        let warning_events = vec![ImportWarning::PrivilegeDenied {
            phase: ExtractionPhase::Tables,
            qualified_name: "sales.secret_ledger".to_string(),
        }];
        introspector.script_extract(
            progress_events.clone(),
            warning_events.clone(),
            Ok(ExtractionOutcome::default()),
            Delivery::Immediate,
        );
        let (progress, warnings, outcome, callbacks) = extraction_callbacks();

        let _handle = introspector.extract(&NullSession, &[], callbacks);

        assert_eq!(*progress.lock().unwrap(), progress_events);
        assert_eq!(*warnings.lock().unwrap(), warning_events);
        assert_eq!(
            outcome.lock().unwrap().take(),
            Some(Ok(ExtractionOutcome::default()))
        );
    }

    #[test]
    fn extract_delivers_the_scripted_failure_with_no_progress_or_warnings() {
        let introspector = FakeIntrospector::new();
        introspector.script_extract(
            vec![],
            vec![],
            Err(IntrospectionFailure::ConnectionLost),
            Delivery::Immediate,
        );
        let (progress, warnings, outcome, callbacks) = extraction_callbacks();

        let _handle = introspector.extract(&NullSession, &[], callbacks);

        assert!(progress.lock().unwrap().is_empty());
        assert!(warnings.lock().unwrap().is_empty());
        assert_eq!(
            outcome.lock().unwrap().take(),
            Some(Err(IntrospectionFailure::ConnectionLost))
        );
    }

    #[test]
    fn cancelling_a_deferred_extract_before_drain_prevents_every_callback() {
        let introspector = FakeIntrospector::new();
        introspector.script_extract(
            vec![ExtractionProgress::PhaseStarted(ExtractionPhase::Tables)],
            vec![],
            Ok(ExtractionOutcome::default()),
            Delivery::Deferred,
        );
        let (progress, warnings, outcome, callbacks) = extraction_callbacks();

        let handle = introspector.extract(&NullSession, &[], callbacks);
        handle.cancel();
        introspector.drain_pending();

        assert!(handle.is_cancelled());
        assert!(progress.lock().unwrap().is_empty());
        assert!(warnings.lock().unwrap().is_empty());
        assert!(outcome.lock().unwrap().is_none());
    }

    #[test]
    fn draining_a_deferred_extract_without_cancelling_delivers_it() {
        let introspector = FakeIntrospector::new();
        introspector.script_extract(
            vec![],
            vec![],
            Ok(ExtractionOutcome::default()),
            Delivery::Deferred,
        );
        let (_progress, _warnings, outcome, callbacks) = extraction_callbacks();

        let handle = introspector.extract(&NullSession, &[], callbacks);
        introspector.drain_pending();

        assert!(!handle.is_cancelled());
        assert_eq!(
            outcome.lock().unwrap().take(),
            Some(Ok(ExtractionOutcome::default()))
        );
    }

    #[test]
    #[should_panic(expected = "no outcome scripted")]
    fn discover_schemas_panics_if_nothing_was_scripted() {
        let introspector = FakeIntrospector::new();
        let _ = introspector.discover_schemas(&NullSession, Box::new(|_| {}));
    }

    #[test]
    #[should_panic(expected = "no outcome scripted")]
    fn extract_panics_if_nothing_was_scripted() {
        let introspector = FakeIntrospector::new();
        let (_progress, _warnings, _outcome, callbacks) = extraction_callbacks();
        let _ = introspector.extract(&NullSession, &[], callbacks);
    }
}
