//! Regression fence for the `schemaTabBar.currentIndex` clamp fix in
//! `crates/ui/qml/SchemaWorkspace.qml`'s own `tabPlaceholderLabel.text`
//! binding (`specs/reverse-engineering/tasks.md` task 23's own diff) —
//! raised by the task's own cascade validation pass as a coverage gap:
//! that fix guards a transient `TabBar.currentIndex === -1` read that only
//! occurs during a *live* empty-to-populated transition against an
//! already-mounted `SchemaWorkspace` (the exact shape `main.qml` itself
//! always presents it in — mounted once, eagerly, well before any import
//! ever runs), and until this file, only the Docker-gated
//! `crates/app/tests/end_to_end_smoke_integration.rs` (behind
//! `postgres-integration-tests`, opt-in) ever drove that transition.
//! `crates/ui/tests/workspace_model_qml.rs`'s own smoke test always calls
//! `WorkspaceModel::set_model(...)` *before* the QML is ever loaded, so it
//! starts pre-populated and never exercises this transition at all — this
//! file closes that gap in the fast, always-on, no-Docker-needed default
//! test loop instead.
//!
//! ## Reproducing the real hand-off, not a shortcut
//!
//! `crate::workspace_model`'s own module doc ("The hand-off: how a
//! successful import's real model reaches this bridge") names the real
//! mechanism: `WorkspaceModel::set_model` is a plain Rust method, never
//! `#[qinvokable]` — QML cannot call it — and the one real caller,
//! `crate::import_wizard::ImportWizardBridge`'s own `on_complete` closure,
//! reaches it by `queue(...)`ing onto `WorkspaceModel`'s own
//! `CxxQtThread` handle from a background completion. This test drives
//! `SchemaWorkspace.qml` directly (mirrors
//! `crates/ui/tests/workspace_model_qml.rs`'s own precedent of loading the
//! real, shipped component without `main.qml`'s wrapping) and reproduces
//! that exact mechanism itself, rather than going through a whole
//! `ImportWizardBridge`/`Introspector` round trip purely to reach the same
//! one call: a genuine, separate `std::thread::spawn` (not a same-thread
//! call) obtains `workspace_model`'s own `qt_thread()` handle *before*
//! `app.exec()` starts, sleeps briefly, then `queue(...)`s the real
//! `set_model` call onto it — exactly the "genuine, separate thread, not a
//! same-thread call" shape `crates/ui/tests/import_wizard_qml.rs`'s own
//! `scenario_cancel` already establishes as this crate's precedent for
//! proving a real cross-thread background hand-off, applied here to the
//! *other* real cross-thread hand-off this crate has
//! (`crate::workspace_model`'s own module doc, above).
//!
//! ## What this test actually observes
//!
//! `SchemaWorkspace.qml`'s own comment on the clamp names the failure mode
//! precisely: an un-clamped `schemaTabBar.currentIndex` briefly reads `-1`
//! for the one binding re-evaluation the `schemaNamesChanged` signal fires
//! before `TabBar` itself settles `currentIndex` to `0` on a later pass,
//! and indexing `names[-1]` hands `trWithArgs` an `undefined` `schemaName`
//! argument — which `ui::i18n::resolver::Resolver` reports as a
//! `tracing::error!`-level interpolation failure
//! (`Resolver::report_interpolation_error`) and tallies on its own,
//! deliberately never-deduplicated `interpolation_error_count()` (its own
//! doc: "deliberately not deduplicated"). That counter is the existing,
//! already-built observation path this test reads — rather than adding a
//! new, QML-side probe purely to re-detect a fact `Resolver` already
//! tracks for exactly this purpose (the "existing bridge property" bias
//! `crates/app/tests/cold_start_integration.rs`'s own module doc names
//! explicitly for an unrelated case) — because it is durable across the
//! whole live transition regardless of which exact event-loop turn this
//! test's own `Timer`s happen to sample, unlike trying to catch the
//! transient `-1` read's own text value directly. With the clamp in place,
//! this count must stay `0` for the whole scenario; removing the clamp
//! reintroduces the exact `Resolver error: Unknown variable: $schemaName`
//! failure `crates/app/tests/end_to_end_smoke_integration.rs` first
//! surfaced, which would then push this count to at least `1`.
//!
//! ## Why `app.exec()` + `Qt.quit()`, not a manual event-pump
//!
//! Same reasoning as `crates/ui/tests/workspace_model_qml.rs`'s own
//! identical module-doc section: `cxx-qt-lib` 0.9.1 exposes no
//! `QCoreApplication::processEvents` equivalent, so a real, bounded
//! `app.exec()` run — driven to a deterministic stop by the wrapper QML
//! document's own `Qt.quit()`, backstopped by a 5 s `Timer` — is how this
//! test lets the real `TabBar`/`Label` bindings actually settle before
//! reading their own state back out.

use std::pin::Pin;
use std::sync::{Arc, Mutex};

use cxx_qt::Threading;
use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString,
    QUrl, QVariant,
};

use pg_schema_core::model::{EntityId, ObjectName, RowSecurity, SchemaModel, Table};
use ui::i18n::bridge_state::LanguageOverridePersister;
use ui::i18n::catalog::{CatalogRegistry, shipped_catalogs};
use ui::i18n::resolver::Resolver;
use ui::i18n::selector::LanguageOverride;
use ui::i18n_bridge::qobject::TranslationBridge;
use ui::qml_smoke_probe::qobject::QmlSmokeProbe;
use ui::qml_test_qobject_variant::qobject_to_qvariant;
use ui::workspace_model::qobject::WorkspaceModel;

/// A no-op sink — mirrors `crates/ui/tests/workspace_model_qml.rs`'s own
/// identically-named/identically-justified fixture (duplicated rather than
/// shared across files, this crate's own established convention for its
/// QML test fixtures).
struct NoopPersister;

impl LanguageOverridePersister for NoopPersister {
    fn persist(&self, _override_: &LanguageOverride) {}
}

/// Builds a real, `configure`d `TranslationBridge` over the real shipped
/// catalogs, and hands back the `Arc<Resolver>` it was built with.
/// Mirrors `crates/ui/tests/workspace_model_qml.rs`'s own
/// `configured_translation_bridge` (duplicated, same rationale as
/// [`NoopPersister`] above), except it also returns the resolver:
/// `TranslationBridge::configure` takes it by `Arc`, so cloning it before
/// the call keeps a second handle onto the exact same, shared resolver the
/// bridge itself uses — this test's own regression assertion reads
/// `Resolver::interpolation_error_count()` directly off that handle after
/// the scenario runs (module doc's own "What this test actually observes"
/// section).
fn configured_translation_bridge() -> (cxx::UniquePtr<TranslationBridge>, Arc<Resolver>) {
    let registry = Arc::new(CatalogRegistry::discover(&shipped_catalogs(), None));
    let resolver = Arc::new(Resolver::new());
    let persister: Arc<dyn LanguageOverridePersister> = Arc::new(NoopPersister);

    let mut bridge = TranslationBridge::new();
    bridge.pin_mut().configure(
        registry,
        Arc::clone(&resolver),
        LanguageOverride::Specific("en".to_string()),
        None,
        persister,
    );
    (bridge, resolver)
}

fn id(value: &str) -> EntityId {
    EntityId::new(value).unwrap()
}

fn name(value: &str) -> ObjectName {
    ObjectName::new(value).unwrap()
}

fn table(value: &str) -> Table {
    Table::new(
        id(&format!("tbl_{value}")),
        name(value),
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

/// One schema, one table — this scenario only needs a real, non-empty
/// model to arrive live; it is not re-proving the tree-flattening
/// coverage `crates/ui/tests/workspace_model_qml.rs`'s own fixtures
/// already own.
fn hr_schema() -> SchemaModel {
    SchemaModel::new(
        id("sch_hr"),
        name("hr"),
        None,
        vec![],
        vec![],
        vec![],
        vec![],
        vec![table("employees")],
        vec![],
        vec![],
        vec![],
        vec![],
    )
}

const WRAPPER_QML: &str = r#"
import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

Window {
    id: root
    visible: true
    width: 800
    height: 600

    required property WorkspaceModel workspaceModel
    required property TranslationBridge translationBridge
    required property QmlSmokeProbe probe

    Timer {
        id: timeoutTimer
        interval: 5000
        running: true
        onTriggered: {
            root.probe.record("timed-out", "true");
            Qt.quit();
        }
    }

    SchemaWorkspace {
        id: workspace
        anchors.fill: parent
        workspaceModel: root.workspaceModel
        translationBridge: root.translationBridge
    }

    Connections {
        target: root.workspaceModel
        function onHasModelChanged() {
            if (root.workspaceModel.hasModel) {
                settleTimer.running = true;
            }
        }
    }

    // A real, non-zero-delay `Timer`, not `Qt.callLater` -- the same
    // "give it a real window to settle" rationale
    // `crates/ui/tests/workspace_model_qml.rs`'s own identical `Timer`s
    // rely on: `schemaTabBar.currentIndex` needs a later pass to settle
    // away from its transient `-1` (`SchemaWorkspace.qml`'s own
    // `tabPlaceholderLabel.text` comment) -- exactly the window this test
    // exists to drive the real binding through.
    Timer {
        id: settleTimer
        interval: 100
        running: false
        repeat: false
        onTriggered: {
            root.probe.record("final-tab-count", workspace.schemaTabBar.count.toString());
            root.probe.record("final-placeholder", workspace.tabPlaceholderLabel.text);
            Qt.quit();
        }
    }

    // Evaluated synchronously as part of construction (bindings, not a
    // deferred callback) -- proves this scenario really did start from the
    // genuinely empty state, before `set_model` ever arrives.
    Component.onCompleted: {
        root.probe.record("initial-has-model", root.workspaceModel.hasModel.toString());
        root.probe.record("initial-tab-count", workspace.schemaTabBar.count.toString());
        root.probe.record("initial-placeholder", workspace.tabPlaceholderLabel.text);
    }
}
"#;

fn recorded(probe: &mut cxx::UniquePtr<QmlSmokeProbe>, key: &str) -> String {
    probe
        .pin_mut()
        .recorded(key)
        .unwrap_or_else(|| panic!("probe never recorded a value for {key:?}"))
}

/// The `workspace-schema-tab-placeholder` catalog message resolved for
/// `schema_name`, computed through the same `TranslationBridge` the
/// wrapper QML uses — mirrors
/// `crates/ui/tests/workspace_model_qml.rs`'s own identically-shaped
/// `expected_tab_placeholder` (duplicated, same rationale as
/// [`NoopPersister`] above).
fn expected_tab_placeholder(
    bridge: &mut cxx::UniquePtr<TranslationBridge>,
    schema_name: &str,
) -> String {
    let mut args = QMap::<QMapPair_QString_QVariant>::default();
    args.insert(
        QString::from("schemaName"),
        QVariant::from(&QString::from(schema_name)),
    );
    bridge
        .pin_mut()
        .tr_with_args(&QString::from("workspace-schema-tab-placeholder"), &args)
        .to_string()
}

#[test]
fn set_model_arriving_live_on_an_already_mounted_empty_workspace_never_hits_an_interpolation_error()
{
    // SAFETY: this is the only `#[test]` in this file, compiled to its own
    // standalone test binary/process under both `cargo-nextest` and plain
    // `cargo test` alike — mirrors every sibling QML test file's own
    // identical `QT_QPA_PLATFORM` note (e.g.
    // `crates/ui/tests/workspace_model_qml.rs`).
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    // Deliberately no `set_model` call here — this scenario's whole point
    // is starting from the real, empty, freshly-mounted state `main.qml`
    // itself always presents `SchemaWorkspace` in before any import runs
    // (module doc's own opening paragraph). `qt_thread()` is obtained
    // before the model is ever handed to QML — the same ordering
    // `crates/app/src/bootstrap.rs`'s own production wiring uses to hand
    // this exact handle to `ImportWizardBridge::configure`.
    let mut workspace_model = WorkspaceModel::new();
    let workspace_model_thread = workspace_model.pin_mut().qt_thread();

    let (mut translation_bridge, resolver) = configured_translation_bridge();
    let mut probe = QmlSmokeProbe::new();

    let mut app = QGuiApplication::new();
    let Some(app) = app.as_mut() else {
        panic!("QGuiApplication::new() returned a null pointer under the offscreen platform");
    };

    let mut engine = QQmlApplicationEngine::new();
    let Some(mut engine) = engine.as_mut() else {
        panic!("QQmlApplicationEngine::new() returned a null pointer");
    };

    let mut initial_properties = QMap::<QMapPair_QString_QVariant>::default();
    initial_properties.insert(
        QString::from("workspaceModel"),
        qobject_to_qvariant(workspace_model.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("translationBridge"),
        qobject_to_qvariant(translation_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("probe"),
        qobject_to_qvariant(probe.pin_mut().upcast_pin()),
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
        &QByteArray::from(WRAPPER_QML.as_bytes()),
        &QUrl::from("file:///schema_workspace_empty_to_populated_wrapper.qml"),
    );
    assert!(
        *loaded.lock().unwrap(),
        "the wrapper QML test document failed to load — see stderr above for the QML engine's \
         own diagnostic"
    );

    // A real, separate thread — not a same-thread call — delivers
    // `set_model` shortly after the event loop starts running: exactly
    // the production shape `crate::import_wizard`'s own `on_complete`
    // closure takes, and the same "genuine, separate `std::thread::spawn`"
    // precedent `crates/ui/tests/import_wizard_qml.rs`'s own
    // `scenario_cancel` already establishes in this crate (module doc's
    // own "Reproducing the real hand-off" section).
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(80));
        workspace_model_thread
            .queue(move |mut workspace: Pin<&mut WorkspaceModel>| {
                workspace.as_mut().set_model(vec![hr_schema()]);
            })
            .expect("queue the real set_model call onto the Qt thread while the event loop runs");
    });

    app.exec();

    assert!(
        probe.pin_mut().recorded("timed-out").is_none(),
        "the empty-to-populated transition must settle well within the 5 s backstop"
    );

    // --- Started genuinely empty --------------------------------------------
    assert_eq!(recorded(&mut probe, "initial-has-model"), "false");
    assert_eq!(recorded(&mut probe, "initial-tab-count"), "0");
    assert_eq!(
        recorded(&mut probe, "initial-placeholder"),
        "",
        "an empty workspace shows no tab placeholder text at all \
         (SchemaWorkspace.qml's own `schemaTabBar.count > 0` guard)"
    );

    // --- Settled after the live transition -----------------------------------
    assert_eq!(recorded(&mut probe, "final-tab-count"), "1");
    assert_eq!(
        recorded(&mut probe, "final-placeholder"),
        expected_tab_placeholder(&mut translation_bridge, "hr"),
        "the placeholder must resolve the real schema name once the live import settles"
    );

    // The regression fence itself (module doc's own "What this test
    // actually observes" section): with `SchemaWorkspace.qml`'s
    // `schemaTabBar.currentIndex` clamp in place, this live transition
    // must never produce a translation interpolation error, even though it
    // drives the binding through the one transient `currentIndex === -1`
    // evaluation that clamp exists to guard.
    assert_eq!(
        resolver.interpolation_error_count(),
        0,
        "the live empty-to-populated transition must never hit a translation interpolation \
         error — a nonzero count means the `schemaTabBar.currentIndex` clamp in \
         SchemaWorkspace.qml regressed"
    );
}
