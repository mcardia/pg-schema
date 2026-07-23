//! The import wizard's QML smoke test (`specs/reverse-engineering/
//! tasks.md` task 21, plan.md's own "`ui` bridge + QML" test-strategy row:
//! "smoke test for wizard flow"): drives the real, shipped
//! `crates/ui/qml/ImportWizard.qml` through a real, offscreen
//! `QQmlApplicationEngine`, wired to a real `ImportWizardBridge` over a
//! local `Introspector` test double — mirrors
//! `crates/ui/tests/workspace_empty_state_qml.rs`'s own precedent of
//! loading a real, shipped component directly (not through `main.qml`'s
//! own `ImportWizardDialog.qml` wrapper, whose own lazy-`Loader` shell adds
//! nothing this test needs to re-prove — `ImportWizardDialog.qml`'s own
//! module doc already explains that wrapper's own rationale).
//!
//! ## Driving the wizard: its own public API, not synthetic clicks
//!
//! `wizard.selectedConnectionId = ...; wizard.startDiscovery();` and
//! `wizard.cancelTheImport()` below call the real component's own
//! `function`s and `property`s directly — the same level of interaction
//! fidelity `crates/ui/tests/workspace_empty_state_qml.rs`'s own
//! `emptyState.manageConnectionsAction.trigger()` already establishes as
//! accepted in this crate (a real, public entry point on the shipped
//! component, not a synthetic OS-level click): what this test proves is
//! that the *real* `ImportWizard.qml` — including its own internal
//! `Connections { target: root.importWizardBridge }` handlers — correctly
//! drives `currentStep`/`selectedSchemaCount`/`resultKind` end to end
//! against a real `ImportWizardBridge`, not that a `Button` dispatches a
//! click.
//!
//! ## Why `app.exec()` + `Qt.quit()`, not a manual event-pump
//!
//! `ImportWizardBridge`'s async operations complete via `CxxQtThread::queue(...)`
//! (`crates/ui/src/import_wizard.rs`'s own "Thread marshaling" section) —
//! even a same-thread `queue(...)` call only *posts* an event; nothing
//! dispatches it until the Qt event loop actually runs an iteration.
//! `cxx-qt-lib` 0.9.1 exposes no `QCoreApplication::processEvents`
//! equivalent, so this test drives the real event loop via
//! `QGuiApplication::exec()` and lets the wrapper QML document itself call
//! the global `Qt.quit()` once it observes the terminal state it is
//! waiting for (`onCurrentStepChanged`, below) — the same mechanism
//! `crates/app/src/main.rs`'s own production `exec()` call already relies
//! on, just driven to a deterministic stopping point by the test document
//! instead of a real window close. A QML `Timer` (`timeoutTimer` below)
//! bounds every scenario at 5 seconds so a genuine regression fails fast
//! with a clear, recorded `"timed-out"` marker instead of hanging the test
//! process forever.
//!
//! ## The cancellation scenario: a real cross-thread race, not a mock
//!
//! `scenario_cancel` schedules `FakeIntrospector::drain_extract` from a
//! genuine, separate `std::thread::spawn` — not a same-thread call — so
//! the deferred outcome really does arrive via `CxxQtThread::queue(...)`
//! from another thread while `app.exec()` is actively running, exactly the
//! production shape ADR-006/`docs/standards/CXX-QT.md` require every
//! background completion to take. The 200 ms `quitDelayTimer` (started
//! only once `currentStep` reaches the cancelled result step) gives that
//! background delivery a real window to arrive and be dropped by
//! `ImportWizardState`'s own per-attempt token before this test asserts
//! `resultKind` never flipped away from `"cancelled"`.
//!
//! ## The step-0 fallback scenario: the real connection picker, not a bypass
//!
//! `scenario_step0_fallback` is the one scenario that never calls
//! `startDiscovery()` at all — it renders `ImportWizard.qml`'s real step-0
//! connection-picker `ListView`/delegates directly
//! (`STEP0_WRAPPER_PREAMBLE`, not `WRAPPER_PREAMBLE`'s auto-kick-off,
//! which would advance straight past step 0 before this scenario ever got
//! to inspect it) against one saved definition, first with no live
//! session and then, after connecting it, against a *fresh* `ImportWizard`
//! instance — proving `connectedDefinitionsCount`
//! (`crates/ui/qml/ImportWizard.qml`'s own doc) correctly gates the "no
//! connections" fallback message and "Open Connections…" button on
//! whether any *connected* definition exists, not merely on how many are
//! saved.
//!
//! ## One `#[test]`, one `QGuiApplication`, four sequential scenarios
//!
//! `scenario_success`/`scenario_blocked`/`scenario_cancel`/
//! `scenario_step0_fallback` are plain functions, not `#[test]`s of their
//! own — a single wrapping `#[test]`
//! (`the_wizard_flow_covers_success_blocked_cancel_and_step0_fallback_scenarios`,
//! at the bottom of this file) constructs *one* `QGuiApplication` and
//! passes it (reborrowed via `Pin::as_mut`) to all four in turn. Two
//! hazards, both verified directly rather than merely inferred:
//!
//! - Four separate `#[test]` functions, each constructing its own
//!   `QGuiApplication`, run as concurrent threads under libtest's own
//!   default harness and segfault (Qt supports at most one
//!   `QGuiApplication` *alive* at a time in a process) — `cargo nextest
//!   run`'s own per-test process isolation happened to mask this, but
//!   `docs/standards/TESTING.md` still names plain `cargo test` as
//!   remaining valid locally, so this file does not rely on nextest's
//!   isolation to be correct — the same reasoning
//!   `crates/ui/tests/workspace_recovery_warning_qml.rs`'s own two-scenario
//!   structure already established.
//! - Less obviously: constructing a *second* `QGuiApplication` sequentially
//!   in the same process, after a first one already ran and was dropped,
//!   hangs the offscreen QPA platform indefinitely on the next `exec()` —
//!   not merely unsafe, genuinely unusable. `run_scenario` therefore takes
//!   an existing `Pin<&mut QGuiApplication>` rather than constructing its
//!   own; only the `QQmlApplicationEngine` is fresh per scenario, exactly
//!   like `workspace_recovery_warning_qml.rs`'s own "one `QGuiApplication`,
//!   one engine per scenario" shape.

use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use cxx_qt::Threading;
use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString,
    QUrl, QVariant,
};

use pg_schema_core::connection::{
    ConnectionDefinition, ConnectionName, DatabaseName, DefinitionId, DefinitionsCollection, Host,
    Port, TlsMode, Username,
};
use pg_schema_core::model::ObjectName;
use pg_schema_core::ports::{
    CancellationHandle, DbGateway, DbSession, DefinitionStore, DefinitionStoreError,
    DisconnectNotice, Secret, SecretStore, SecretStoreError, SessionOutcomeCallback,
    TestOutcomeCallback,
};
use pg_schema_core::reverse_engineering::{
    ExtractedSchema, ExtractionCallbacks, ExtractionOutcome, ExtractionPhase, ExtractionProgress,
    ImportWarning, IntrospectionFailure, Introspector, SchemaDiscoveryCallback,
};
use pg_schema_core::session::SessionRegistry;
use ui::connection_manager::qobject::ConnectionManagerBridge;
use ui::definitions_model::qobject::DefinitionsModel;
use ui::i18n::bridge_state::LanguageOverridePersister;
use ui::i18n::catalog::{CatalogRegistry, shipped_catalogs};
use ui::i18n::resolver::Resolver;
use ui::i18n::selector::LanguageOverride;
use ui::i18n_bridge::qobject::TranslationBridge;
use ui::import_wizard::qobject::ImportWizardBridge;
use ui::qml_smoke_probe::qobject::QmlSmokeProbe;
use ui::qml_test_qobject_variant::qobject_to_qvariant;
use ui::workspace_model::qobject::WorkspaceModel;

// ---------------------------------------------------------------------------
// Fakes -- duplicated rather than shared across the crate boundary, the
// same call every sibling QML test file in this crate already makes
// (`crates/ui/tests/workspace_recovery_warning_qml.rs`'s own
// `AlwaysUnavailableSecretStore` doc: "mirrors ... own identically-shaped,
// identically-justified fixture"); `pg_schema_core::ports::fakes` and
// `pg_schema_core::reverse_engineering::fakes` are both `pub(crate)` to
// that crate and unreachable from here regardless.
// ---------------------------------------------------------------------------

struct NoopPersister;

impl LanguageOverridePersister for NoopPersister {
    fn persist(&self, _override_: &LanguageOverride) {}
}

fn configured_translation_bridge() -> cxx::UniquePtr<TranslationBridge> {
    let registry = Arc::new(CatalogRegistry::discover(&shipped_catalogs(), None));
    let resolver = Arc::new(Resolver::new());
    let persister: Arc<dyn LanguageOverridePersister> = Arc::new(NoopPersister);

    let mut bridge = TranslationBridge::new();
    bridge.pin_mut().configure(
        registry,
        resolver,
        LanguageOverride::Specific("en".to_string()),
        None,
        persister,
    );
    bridge
}

/// Always unavailable -- neither `ConnectionManagerBridge` nor
/// `DefinitionsModel` ever reach the secret store in this test's own flow
/// (no CRUD, no connect attempt is ever made through the bridge's own
/// invokables -- the one live session this test needs is registered
/// directly on the shared `SessionRegistry`, below).
struct AlwaysUnavailableSecretStore;

impl SecretStore for AlwaysUnavailableSecretStore {
    fn is_available(&self) -> bool {
        false
    }

    fn store(&self, _id: DefinitionId, _password: Secret) -> Result<(), SecretStoreError> {
        Err(SecretStoreError::Unavailable)
    }

    fn retrieve(&self, _id: DefinitionId) -> Result<Option<Secret>, SecretStoreError> {
        Err(SecretStoreError::Unavailable)
    }

    fn delete(&self, _id: DefinitionId) -> Result<(), SecretStoreError> {
        Err(SecretStoreError::Unavailable)
    }
}

/// Never actually called: the shared `DefinitionsCollection` this test
/// pre-seeds is handed to `DefinitionsModel::configure` directly, with no
/// `.load()` call (unlike `crates/ui/tests/workspace_recovery_warning_qml.rs`'s
/// own real-adapter test, this one does not exercise persistence at all).
struct UnusedDefinitionStore;

impl DefinitionStore for UnusedDefinitionStore {
    fn load(&self) -> Result<DefinitionsCollection, DefinitionStoreError> {
        Ok(DefinitionsCollection::new())
    }

    fn save(&self, _collection: &DefinitionsCollection) -> Result<(), DefinitionStoreError> {
        Ok(())
    }
}

/// Never actually called: `SessionRegistry::connect` (this test's own
/// setup) takes an already-open session directly, and no CRUD/test-connect
/// invokable ever runs against `ConnectionManagerBridge` in this test's own
/// flow.
#[derive(Default)]
struct UnusedDbGateway {
    disconnect_calls: AtomicU32,
}

impl DbGateway for UnusedDbGateway {
    fn test_connection(
        &self,
        _definition: &ConnectionDefinition,
        _credential: Option<Secret>,
        _on_complete: TestOutcomeCallback,
    ) -> Box<dyn CancellationHandle> {
        unimplemented!("never exercised by this test's own flow")
    }

    fn open_session(
        &self,
        _definition: &ConnectionDefinition,
        _credential: Option<Secret>,
        _on_complete: SessionOutcomeCallback,
    ) -> Box<dyn CancellationHandle> {
        unimplemented!("never exercised by this test's own flow")
    }

    fn disconnect(&self, _session: Box<dyn DbSession>) {
        self.disconnect_calls.fetch_add(1, Ordering::SeqCst);
    }
}

struct FakeSession;

impl DbSession for FakeSession {
    fn on_unsolicited_disconnect(&self, _listener: DisconnectNotice) {}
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Delivery {
    Immediate,
    Deferred,
}

/// Deliberately carries no `cancelled` flag, unlike a cooperative fake --
/// see `drain_extract`'s own doc for why.
struct PendingExtract {
    progress: Vec<ExtractionProgress>,
    warnings: Vec<ImportWarning>,
    outcome: Result<ExtractionOutcome, IntrospectionFailure>,
    callbacks: ExtractionCallbacks,
}

/// A minimal, single-script `Introspector` double -- see
/// `crates/ui/src/import_wizard_state.rs`'s own test-local
/// `FakeIntrospector` for the identical shape and rationale (duplicated
/// here rather than shared, per this module doc's own "Fakes" section).
#[derive(Default)]
struct FakeIntrospector {
    discover_outcome: Mutex<Option<Result<Vec<ObjectName>, IntrospectionFailure>>>,
    extract_progress: Mutex<Vec<ExtractionProgress>>,
    extract_warnings: Mutex<Vec<ImportWarning>>,
    extract_outcome: Mutex<Option<Result<ExtractionOutcome, IntrospectionFailure>>>,
    extract_delivery: Mutex<Option<Delivery>>,
    pending_extract: Mutex<Option<PendingExtract>>,
}

impl FakeIntrospector {
    fn script_discover(&self, outcome: Result<Vec<ObjectName>, IntrospectionFailure>) {
        *self.discover_outcome.lock().unwrap() = Some(outcome);
    }

    fn script_extract(
        &self,
        progress: Vec<ExtractionProgress>,
        outcome: Result<ExtractionOutcome, IntrospectionFailure>,
        delivery: Delivery,
    ) {
        *self.extract_progress.lock().unwrap() = progress;
        *self.extract_outcome.lock().unwrap() = Some(outcome);
        *self.extract_delivery.lock().unwrap() = Some(delivery);
    }

    /// Delivers the pending deferred `extract` progress/outcome, if any --
    /// called from a real background thread by the cancellation scenario
    /// (module doc's own "cancellation scenario" section). Deliberately
    /// unconditional: it never consults whether the returned
    /// `CancellationHandle` was cancelled first, mirroring
    /// `crate::view_model::ConnectionOpsState`'s own test suite's
    /// `drain_pending_ignoring_cancellation` fake and its identical
    /// rationale — every port's cancellation contract is "best effort... a
    /// late result may still arrive," so a test proving the *consumer*
    /// (`ImportWizardState`'s own per-attempt token) is what actually
    /// guarantees correctness must exercise a port that keeps delivering
    /// regardless, not one that cooperatively self-suppresses and never
    /// gives the consumer's own guard anything real to drop.
    fn drain_extract(&self) {
        if let Some(pending) = self.pending_extract.lock().unwrap().take() {
            for event in pending.progress {
                (pending.callbacks.on_progress)(event);
            }
            for warning in pending.warnings {
                (pending.callbacks.on_warning)(warning);
            }
            (pending.callbacks.on_complete)(pending.outcome);
        }
    }
}

impl Introspector for FakeIntrospector {
    fn discover_schemas(
        &self,
        _session: &dyn DbSession,
        on_complete: SchemaDiscoveryCallback,
    ) -> Box<dyn CancellationHandle> {
        let outcome = self
            .discover_outcome
            .lock()
            .unwrap()
            .clone()
            .expect("script_discover must be called before discover_schemas");
        on_complete(outcome);
        Box::new(FakeCancellationHandle {
            cancelled: Arc::new(AtomicBool::new(false)),
        })
    }

    fn extract(
        &self,
        _session: &dyn DbSession,
        _schemas: &[ObjectName],
        callbacks: ExtractionCallbacks,
    ) -> Box<dyn CancellationHandle> {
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

fn name(value: &str) -> ObjectName {
    ObjectName::new(value).unwrap()
}

fn definition(connection_name: &str) -> ConnectionDefinition {
    ConnectionDefinition::new(
        ConnectionName::new(connection_name).unwrap(),
        Host::new("db.example.com").unwrap(),
        Port::new(5432).unwrap(),
        DatabaseName::new("app").unwrap(),
        Username::new("alice").unwrap(),
        TlsMode::VerifyFull,
    )
}

/// Everything one scenario needs: a `DefinitionsCollection` with one saved
/// definition, connected in a shared `SessionRegistry`, wired into a real
/// `ConnectionManagerBridge`/`DefinitionsModel`/`ImportWizardBridge` triple
/// -- the exact same "reuse `ConnectionManagerBridge::session_registry()`"
/// wiring `crates/app/src/main.rs`'s own composition root performs.
struct Harness {
    definition_id: DefinitionId,
    definitions_model: cxx::UniquePtr<DefinitionsModel>,
    connection_manager_bridge: cxx::UniquePtr<ConnectionManagerBridge>,
    import_wizard_bridge: cxx::UniquePtr<ImportWizardBridge>,
    translation_bridge: cxx::UniquePtr<TranslationBridge>,
    /// Reverse-engineering task 22's own hand-off target — a real,
    /// sibling `WorkspaceModel` bridge, wired into `import_wizard_bridge`'s
    /// own `configure` exactly as `crates/app/src/main.rs`'s real
    /// composition root does. `scenario_success` (below) is this harness's
    /// one direct proof that a successful import's real model actually
    /// reaches it — closing the "genuine gap"
    /// `crate::import_wizard`'s own module doc names.
    workspace_model: cxx::UniquePtr<WorkspaceModel>,
}

/// Shared builder behind `build_harness`/`build_harness_disconnected` --
/// the only difference between the two is whether the one saved
/// definition's session is registered up front.
fn build_harness_impl(
    introspector: Arc<dyn Introspector>,
    connect_initial_session: bool,
) -> Harness {
    let mut collection = DefinitionsCollection::new();
    let definition_id = collection.add(definition("prod")).unwrap();
    let definitions = Arc::new(Mutex::new(collection));

    let secrets: Arc<dyn SecretStore> = Arc::new(AlwaysUnavailableSecretStore);
    let store: Arc<dyn DefinitionStore> = Arc::new(UnusedDefinitionStore);
    let gateway: Arc<dyn DbGateway> = Arc::new(UnusedDbGateway::default());

    let mut definitions_model = DefinitionsModel::new();
    definitions_model
        .pin_mut()
        .configure(Arc::clone(&secrets), store, Arc::clone(&definitions));

    let mut connection_manager_bridge = ConnectionManagerBridge::new();
    connection_manager_bridge.pin_mut().configure(
        Arc::clone(&gateway),
        Arc::clone(&definitions),
        secrets,
    );
    let session_registry: Arc<SessionRegistry> = connection_manager_bridge.session_registry();
    if connect_initial_session {
        session_registry
            .connect(definition_id, Box::new(FakeSession), Box::new(|| {}))
            .expect("a fresh registry always accepts the first connect for a given id");
    }

    let mut workspace_model = WorkspaceModel::new();
    let mut import_wizard_bridge = ImportWizardBridge::new();
    import_wizard_bridge.pin_mut().configure(
        introspector,
        session_registry,
        workspace_model.pin_mut().qt_thread(),
    );

    let translation_bridge = configured_translation_bridge();

    Harness {
        definition_id,
        definitions_model,
        connection_manager_bridge,
        import_wizard_bridge,
        translation_bridge,
        workspace_model,
    }
}

fn build_harness(introspector: Arc<dyn Introspector>) -> Harness {
    build_harness_impl(introspector, true)
}

/// Like `build_harness`, but leaves the one saved definition's session
/// unregistered -- the "saved but currently disconnected" state
/// `scenario_step0_fallback` (below) exercises: the ordinary case on a
/// fresh app launch, or after any session drops. Connecting it
/// afterwards, if a scenario needs to, is a plain call on the returned
/// `Harness`'s own `connection_manager_bridge.session_registry()` -- the
/// exact same `SessionRegistry` instance every bridge in the returned
/// harness already shares.
fn build_harness_disconnected(introspector: Arc<dyn Introspector>) -> Harness {
    build_harness_impl(introspector, false)
}

/// A single-schema, no-op `ExtractionOutcome` -- enough for
/// `ImportOrchestrator::import`'s own assembly step to produce a real,
/// one-schema `ImportOutcome`, proving `schema_count` travels end to end
/// through the real bridge and QML, not just through
/// `crates/ui/src/import_wizard_state.rs`'s own already-covered unit tests.
fn one_schema_extraction_outcome() -> ExtractionOutcome {
    ExtractionOutcome::new(vec![ExtractedSchema::new(
        name("public"),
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
    )])
}

fn recorded(probe: &mut cxx::UniquePtr<QmlSmokeProbe>, key: &str) -> String {
    probe
        .pin_mut()
        .recorded(key)
        .unwrap_or_else(|| panic!("probe never recorded a value for {key:?}"))
}

/// Runs `wrapper_qml` against `harness`, with `connectionId`/`probe` as
/// additional initial properties -- shared setup for every scenario below.
/// Returns once the wrapper document calls the global `Qt.quit()` (every
/// wrapper below does so exactly once, either at its own terminal state or
/// at `timeoutTimer`'s 5 s backstop -- module doc's own "Why `app.exec()`"
/// section). Takes the *one* `QGuiApplication` this whole test constructs
/// (`the_wizard_flow_covers_success_blocked_and_cancel_scenarios`, this
/// file's own module doc's "One `#[test]`, one `QGuiApplication`, three
/// sequential scenarios" section) rather than constructing its own: Qt
/// does not reliably support
/// constructing a second `QGuiApplication` in the same process after a
/// first one was destroyed, even sequentially, not just concurrently
/// (verified directly -- constructing one per scenario hung the second
/// scenario indefinitely under the offscreen QPA platform). Only the
/// `QQmlApplicationEngine` is fresh per scenario, mirroring
/// `crates/ui/tests/workspace_recovery_warning_qml.rs`'s own identical
/// "one `QGuiApplication`, one engine per scenario" shape.
fn run_scenario(
    app: Pin<&mut QGuiApplication>,
    harness: &mut Harness,
    wrapper_qml: &str,
    probe: &mut cxx::UniquePtr<QmlSmokeProbe>,
) {
    let mut engine = QQmlApplicationEngine::new();
    let Some(mut engine) = engine.as_mut() else {
        panic!("QQmlApplicationEngine::new() returned a null pointer");
    };

    let mut initial_properties = QMap::<QMapPair_QString_QVariant>::default();
    initial_properties.insert(
        QString::from("definitionsModel"),
        qobject_to_qvariant(harness.definitions_model.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("connectionManagerBridge"),
        qobject_to_qvariant(harness.connection_manager_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("importWizardBridge"),
        qobject_to_qvariant(harness.import_wizard_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("translationBridge"),
        qobject_to_qvariant(harness.translation_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("probe"),
        qobject_to_qvariant(probe.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("connectionId"),
        QVariant::from(&(harness.definition_id.value() as i64)),
    );
    engine.as_mut().set_initial_properties(&initial_properties);

    let loaded = Arc::new(Mutex::new(false));
    let loaded_flag = Arc::clone(&loaded);
    let _guard = engine
        .as_mut()
        .on_object_created(move |_engine, qobject, _url| {
            *loaded_flag.lock().unwrap() = !qobject.is_null();
        });
    engine.as_mut().load_data(
        &QByteArray::from(wrapper_qml.as_bytes()),
        &QUrl::from("file:///import_wizard_wrapper.qml"),
    );
    assert!(
        *loaded.lock().unwrap(),
        "the wrapper QML test document failed to load -- see stderr above for the QML engine's \
         own diagnostic"
    );

    app.exec();
}

/// Every wrapper below shares this preamble: required properties, the
/// `ImportWizard` instance (`id: wizard`) hosted inside a `Window` (mirrors
/// `crates/ui/tests/workspace_empty_state_qml.rs`'s own identical need for
/// a window context so its `ListView`/delegates lay out under the
/// offscreen QPA platform), and a 5 s `timeoutTimer` backstop.
const WRAPPER_PREAMBLE: &str = r#"
import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

Window {
    id: root
    visible: true
    width: 800
    height: 600

    required property DefinitionsModel definitionsModel
    required property ConnectionManagerBridge connectionManagerBridge
    required property ImportWizardBridge importWizardBridge
    required property TranslationBridge translationBridge
    required property QmlSmokeProbe probe
    required property double connectionId

    Timer {
        id: timeoutTimer
        interval: 5000
        running: true
        onTriggered: {
            root.probe.record("timed-out", "true");
            Qt.quit();
        }
    }

    ImportWizard {
        id: wizard
        anchors.fill: parent
        definitionsModel: root.definitionsModel
        connectionManagerBridge: root.connectionManagerBridge
        importWizardBridge: root.importWizardBridge
        translationBridge: root.translationBridge
    }

    Component.onCompleted: {
        // Deferred via `Qt.callLater`, not called directly here: QML's own
        // component-completion order between this document's root and
        // `wizard`'s own nested `Component.onCompleted: root.resetWizard()`
        // (`ImportWizard.qml`'s own doc) is not guaranteed to run this
        // handler *after* that reset -- `callLater` guarantees the whole
        // tree (including `wizard`'s own reset) has already settled before
        // this scenario's own kick-off runs.
        Qt.callLater(function () {
            wizard.selectedConnectionId = root.connectionId;
            wizard.startDiscovery();
        });
    }
"#;

/// A step-0-only variant of `WRAPPER_PREAMBLE`, sharing its exact property
/// set (so `run_scenario`'s own unconditional `initial_properties` still
/// apply unchanged) but performing no auto-kick-off into discovery --
/// `scenario_step0_fallback` (below) needs `ImportWizard`'s real step-0
/// connection-picker `ListView`/delegates to actually settle and render,
/// which `WRAPPER_PREAMBLE`'s own `Qt.callLater(() => { ...
/// startDiscovery(); })` would advance straight past before this scenario
/// ever gets to inspect it. Each caller supplies its own
/// `Component.onCompleted` (deferred via `Qt.callLater`, for the same
/// "wait for `wizard`'s own `resetWizard()` to have settled first" reason
/// `WRAPPER_PREAMBLE`'s own doc gives above) plus the closing `}` for
/// `Window`.
const STEP0_WRAPPER_PREAMBLE: &str = r#"
import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

Window {
    id: root
    visible: true
    width: 800
    height: 600

    required property DefinitionsModel definitionsModel
    required property ConnectionManagerBridge connectionManagerBridge
    required property ImportWizardBridge importWizardBridge
    required property TranslationBridge translationBridge
    required property QmlSmokeProbe probe
    required property double connectionId

    Timer {
        id: timeoutTimer
        interval: 5000
        running: true
        onTriggered: {
            root.probe.record("timed-out", "true");
            Qt.quit();
        }
    }

    ImportWizard {
        id: wizard
        anchors.fill: parent
        definitionsModel: root.definitionsModel
        connectionManagerBridge: root.connectionManagerBridge
        importWizardBridge: root.importWizardBridge
        translationBridge: root.translationBridge
    }
"#;

/// Scenario 1: schema discovery, pre-selection, progress, and a successful
/// result. Not its own `#[test]` -- see this file's own module doc,
/// "One `#[test]`, four sequential scenarios," for why.
fn scenario_success(app: Pin<&mut QGuiApplication>) {
    let fake = Arc::new(FakeIntrospector::default());
    fake.script_discover(Ok(vec![name("public"), name("sales")]));
    fake.script_extract(
        vec![
            ExtractionProgress::PhaseStarted(ExtractionPhase::Tables),
            ExtractionProgress::PhaseCompleted {
                phase: ExtractionPhase::Tables,
                object_count: 3,
            },
        ],
        Ok(one_schema_extraction_outcome()),
        Delivery::Immediate,
    );
    let mut harness = build_harness(Arc::clone(&fake) as Arc<dyn Introspector>);
    let mut probe = QmlSmokeProbe::new();

    let wrapper = format!(
        r#"{WRAPPER_PREAMBLE}
    Connections {{
        target: wizard
        function onSelectedSchemaCountChanged() {{
            if (wizard.currentStep === 1 && wizard.selectedSchemaCount > 0) {{
                wizard.startTheImport();
            }}
        }}
        function onCurrentStepChanged() {{
            if (wizard.currentStep === 3) {{
                root.probe.record("result-kind", wizard.resultKind);
                root.probe.record("result-schema-count", wizard.resultSchemaCount.toString());
                root.probe.record("result-notice-count", wizard.resultExternalReferenceNoticeCount.toString());
                root.probe.record("result-warning-count", wizard.resultWarningCount.toString());
                root.probe.record("phases-completed", wizard.phasesCompleted.toString());
                Qt.quit();
            }}
        }}
    }}
}}
"#
    );

    run_scenario(app, &mut harness, &wrapper, &mut probe);

    assert!(
        probe.pin_mut().recorded("timed-out").is_none(),
        "the wizard flow must reach step 3 well within the 5 s backstop"
    );
    assert_eq!(recorded(&mut probe, "result-kind"), "success");
    assert_eq!(recorded(&mut probe, "result-schema-count"), "1");
    assert_eq!(recorded(&mut probe, "result-notice-count"), "0");
    assert_eq!(recorded(&mut probe, "result-warning-count"), "0");
    assert_eq!(recorded(&mut probe, "phases-completed"), "1");

    // The genuine gap task 22 closes (`crate::import_wizard`'s own module
    // doc): a successful import's real model must reach the sibling
    // `WorkspaceModel` bridge, not just the three summary counts already
    // asserted above.
    assert!(
        harness.workspace_model.has_model(),
        "a successful import must hand its real model to the sibling WorkspaceModel bridge"
    );
    let schema_names: Vec<String> = harness
        .workspace_model
        .schema_names()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        schema_names,
        vec!["public".to_string()],
        "the retained model's own schema names must match the real ImportOutcome, not be re-derived"
    );
}

/// Scenario 2: the zero-visible-schemas exception. Not its own `#[test]` —
/// see this file's own module doc.
fn scenario_blocked(app: Pin<&mut QGuiApplication>) {
    let fake = Arc::new(FakeIntrospector::default());
    fake.script_discover(Ok(vec![]));
    let mut harness = build_harness(Arc::clone(&fake) as Arc<dyn Introspector>);
    let mut probe = QmlSmokeProbe::new();

    let wrapper = format!(
        r#"{WRAPPER_PREAMBLE}
    Connections {{
        target: wizard
        function onBlockedChanged() {{
            if (wizard.blocked) {{
                root.probe.record("blocked", "true");
                root.probe.record("current-step", wizard.currentStep.toString());
                Qt.quit();
            }}
        }}
    }}
}}
"#
    );

    run_scenario(app, &mut harness, &wrapper, &mut probe);

    assert!(
        probe.pin_mut().recorded("timed-out").is_none(),
        "the blocked outcome must be reported well within the 5 s backstop"
    );
    assert_eq!(recorded(&mut probe, "blocked"), "true");
    assert_eq!(
        recorded(&mut probe, "current-step"),
        "1",
        "zero visible schemas blocks the import at the schema-selection step, per spec.md's \
         exception -- it does not advance to progress"
    );
    assert!(
        !harness.workspace_model.has_model(),
        "the blocked exception never reaches start_import at all, so the retained workspace \
         model must stay untouched"
    );
}

/// Scenario 3: a real, cross-thread cancellation race. Not its own
/// `#[test]` — see this file's own module doc.
fn scenario_cancel(app: Pin<&mut QGuiApplication>) {
    let fake = Arc::new(FakeIntrospector::default());
    fake.script_discover(Ok(vec![name("public")]));
    fake.script_extract(
        vec![],
        Ok(one_schema_extraction_outcome()),
        Delivery::Deferred,
    );
    let mut harness = build_harness(Arc::clone(&fake) as Arc<dyn Introspector>);
    let mut probe = QmlSmokeProbe::new();

    // A real, separate thread -- not a same-thread call -- delivers the
    // deferred `extract` outcome shortly after cancellation, exactly the
    // production shape a background runtime's completion callback takes
    // (module doc's own "cancellation scenario" section).
    let fake_for_thread = Arc::clone(&fake);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(60));
        fake_for_thread.drain_extract();
    });

    let wrapper = format!(
        r#"{WRAPPER_PREAMBLE}
    Timer {{
        id: quitDelayTimer
        interval: 200
        running: false
        repeat: false
        onTriggered: {{
            root.probe.record("result-kind", wizard.resultKind);
            Qt.quit();
        }}
    }}

    Connections {{
        target: wizard
        function onSelectedSchemaCountChanged() {{
            if (wizard.currentStep === 1 && wizard.selectedSchemaCount > 0) {{
                wizard.startTheImport();
            }}
        }}
        function onCurrentStepChanged() {{
            if (wizard.currentStep === 2) {{
                // Deferred via `Qt.callLater`, not called directly here:
                // `startTheImport()` sets `currentStep = 2` *before* it
                // calls `importWizardBridge.startImport(...)` (`ImportWizard.qml`'s
                // own body), and this handler fires synchronously,
                // re-entrantly, from that very property assignment — a
                // direct `cancelTheImport()` call here would race ahead of
                // `startImport(...)` ever actually reaching the bridge,
                // cancelling an attempt that has not started yet rather
                // than the real one this scenario means to race against.
                // `callLater` guarantees `startTheImport()`'s own body has
                // fully finished (including the real `startImport(...)`
                // call) before this fires.
                Qt.callLater(function () {{
                    wizard.cancelTheImport();
                }});
            }} else if (wizard.currentStep === 3 && !quitDelayTimer.running) {{
                // Give the background thread's late delivery a real window
                // to arrive (and be dropped) before this scenario ends.
                quitDelayTimer.running = true;
            }}
        }}
    }}
}}
"#
    );

    run_scenario(app, &mut harness, &wrapper, &mut probe);

    assert!(
        probe.pin_mut().recorded("timed-out").is_none(),
        "cancellation must reach the result step well within the 5 s backstop"
    );
    assert_eq!(
        recorded(&mut probe, "result-kind"),
        "cancelled",
        "a late outcome delivered after cancelImport() must never overwrite the cancelled \
         result -- ImportWizardState's own per-attempt token must have dropped it"
    );
    assert!(
        !harness.workspace_model.has_model(),
        "a cancelled import's late outcome must never reach the retained workspace model \
         either -- the same per-attempt token that suppresses resultKind must suppress this too"
    );
}

/// Scenario 4: step 0's own fallback affordance -- proves the fix behind
/// `crates/ui/qml/ImportWizard.qml`'s `connectedDefinitionsCount` property
/// (this file's own module doc, "The step-0 fallback scenario"). Unlike
/// the three scenarios above, this one never calls `startDiscovery()` --
/// it renders the real step-0 connection-picker `ListView`/delegates
/// directly (`STEP0_WRAPPER_PREAMBLE`) against one saved definition, first
/// with no live session (the ordinary case on a fresh app launch, or after
/// any session drops -- the exact bug this fix closes) and then, after
/// connecting that same definition, against a *fresh* `ImportWizard`
/// instance (a fresh engine, mirroring the real app's own "a fresh
/// instance is built every time the dialog opens" contract --
/// `ImportWizard.qml`'s own module doc). Not its own `#[test]` -- see this
/// file's own module doc.
fn scenario_step0_fallback(mut app: Pin<&mut QGuiApplication>) {
    let fake = Arc::new(FakeIntrospector::default());
    let mut harness = build_harness_disconnected(Arc::clone(&fake) as Arc<dyn Introspector>);
    let mut probe = QmlSmokeProbe::new();

    let disconnected_wrapper = format!(
        r#"{STEP0_WRAPPER_PREAMBLE}
    Component.onCompleted: Qt.callLater(function () {{
        root.probe.record("fallback-message-visible", wizard.step0FallbackMessageVisible.toString());
        root.probe.record("open-connections-button-visible", wizard.step0OpenConnectionsButtonVisible.toString());
        Qt.quit();
    }})
}}
"#
    );

    run_scenario(
        app.as_mut(),
        &mut harness,
        &disconnected_wrapper,
        &mut probe,
    );

    assert!(
        probe.pin_mut().recorded("timed-out").is_none(),
        "step 0 must settle and report the real fallback affordance's own visibility well \
         within the 5 s backstop"
    );
    assert_eq!(
        recorded(&mut probe, "fallback-message-visible"),
        "true",
        "a saved-but-currently-disconnected definition must leave the real \"no connections\" \
         fallback message reachable -- this is the ordinary case on a fresh app launch, or after \
         any session drops"
    );
    assert_eq!(
        recorded(&mut probe, "open-connections-button-visible"),
        "true",
        "the real \"Open Connections…\" button must stay reachable alongside the fallback \
         message in the same saved-but-disconnected state"
    );

    let session_registry = harness.connection_manager_bridge.session_registry();
    session_registry
        .connect(
            harness.definition_id,
            Box::new(FakeSession),
            Box::new(|| {}),
        )
        .expect("a freshly disconnected registry always accepts a connect for this id");

    let connected_wrapper = format!(
        r#"{STEP0_WRAPPER_PREAMBLE}
    Component.onCompleted: Qt.callLater(function () {{
        root.probe.record("fallback-message-visible", wizard.step0FallbackMessageVisible.toString());
        root.probe.record("open-connections-button-visible", wizard.step0OpenConnectionsButtonVisible.toString());
        Qt.quit();
    }})
}}
"#
    );

    run_scenario(app, &mut harness, &connected_wrapper, &mut probe);

    assert!(
        probe.pin_mut().recorded("timed-out").is_none(),
        "step 0 must settle and report the real fallback affordance's own visibility well \
         within the 5 s backstop after connecting"
    );
    assert_eq!(
        recorded(&mut probe, "fallback-message-visible"),
        "false",
        "connecting the saved definition, then mounting a fresh wizard instance, must hide the \
         real \"no connections\" fallback message -- it must become unreachable once a \
         connection is actually live"
    );
    assert_eq!(
        recorded(&mut probe, "open-connections-button-visible"),
        "false",
        "the real \"Open Connections…\" button must become unreachable alongside the fallback \
         message once a connection is actually live"
    );
}

/// See this file's own module doc, "One `#[test]`, one `QGuiApplication`,
/// four sequential scenarios," for why all four run from here, sharing
/// one `QGuiApplication`, rather than each being its own `#[test]`.
#[test]
fn the_wizard_flow_covers_success_blocked_cancel_and_step0_fallback_scenarios() {
    // SAFETY: this is the only `#[test]` in this file, so exactly one
    // process runs it under `cargo-nextest` (TESTING.md's primary runner)
    // regardless -- mirrors every sibling QML test file's own identical
    // `QT_QPA_PLATFORM` note.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut app = QGuiApplication::new();
    let Some(mut app) = app.as_mut() else {
        panic!("QGuiApplication::new() returned a null pointer under the offscreen platform");
    };

    scenario_success(app.as_mut());
    scenario_blocked(app.as_mut());
    scenario_cancel(app.as_mut());
    scenario_step0_fallback(app.as_mut());
}
