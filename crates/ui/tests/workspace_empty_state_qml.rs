//! The pre-import empty state's QML test (`specs/reverse-engineering/
//! tasks.md` task 20, plan.md's own "`ui` bridge + QML" test-strategy row):
//! proves spec.md's "Given app start with no model loaded, then the main
//! window shows the menu bar and a pre-import empty state offering the
//! three entry actions: manage connections, import a database, open a
//! project" acceptance criterion, through a real, offscreen
//! `QQmlApplicationEngine` loading the actual shipped
//! `crates/ui/qml/WorkspaceEmptyState.qml` component directly — mirrors
//! `crates/ui/tests/undo_redo_shortcuts_qml.rs`'s own precedent of loading
//! a real, shipped, non-visual-signal-bearing component wrapped in a
//! minimal `Window`, rather than a from-scratch mimic of it.
//!
//! `WorkspaceEmptyState.qml`'s three entry actions are exposed as root-level
//! `readonly property Action` values (`manageConnectionsAction`/
//! `importAction`/`openProjectAction`), mirroring
//! `UndoRedoController.qml`'s own `undoAction`/`redoAction` shape exactly —
//! see that component's own module doc. This is what makes them reachable
//! here without `objectName`: the two internal, un-actioned `Button`s this
//! component wraps them in have no such public surface, but the `Action`s
//! themselves are the component's own declared, public API.
//!
//! `importAction` was disabled at task 20's landing (the wizard it would
//! open did not exist yet); `specs/reverse-engineering/tasks.md` task 21
//! wires it for real (`importRequested`, mirroring `manageConnectionsRequested`
//! exactly) once `ImportWizardDialog.qml` exists to open — this file's own
//! assertions below were updated in that same task.

use std::sync::{Arc, Mutex};

use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString,
    QUrl,
};

use ui::i18n::bridge_state::LanguageOverridePersister;
use ui::i18n::catalog::{CatalogRegistry, shipped_catalogs};
use ui::i18n::resolver::Resolver;
use ui::i18n::selector::LanguageOverride;
use ui::i18n_bridge::qobject::TranslationBridge;
use ui::qml_smoke_probe::qobject::QmlSmokeProbe;
use ui::qml_test_qobject_variant::qobject_to_qvariant;

/// A no-op sink — mirrors `crates/ui/tests/i18n_qml_smoke.rs`'s own
/// identically-named/identically-justified fixture.
struct NoopPersister;

impl LanguageOverridePersister for NoopPersister {
    fn persist(&self, _override_: &LanguageOverride) {}
}

/// Builds a real, `configure`d `TranslationBridge` over the real shipped
/// catalogs — duplicated per this crate's own established convention
/// (`crates/ui/tests/i18n_qml_smoke.rs`'s own `configured_bridge`,
/// `crates/ui/tests/undo_redo_shortcuts_qml.rs`'s own
/// `configured_translation_bridge`).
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

/// A window hosting the real, shipped `WorkspaceEmptyState.qml` directly,
/// reporting the guidance label's text, all three actions' `text`/`enabled`,
/// and a `manageConnectionsRequested`-fired counter through the probe.
const TEST_DOCUMENT_QML: &str = r#"
import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

Window {
    id: root
    visible: true
    width: 100
    height: 100

    required property TranslationBridge translationBridge
    required property QmlSmokeProbe probe

    property int manageConnectionsRequestedCount: 0
    property int importRequestedCount: 0
    property int openProjectRequestedCount: 0

    WorkspaceEmptyState {
        id: emptyState
        anchors.fill: parent
        translationBridge: root.translationBridge
        onManageConnectionsRequested: {
            root.manageConnectionsRequestedCount += 1;
            root.probe.record("manage-connections-requested-count", root.manageConnectionsRequestedCount.toString());
        }
        onImportRequested: {
            root.importRequestedCount += 1;
            root.probe.record("import-requested-count", root.importRequestedCount.toString());
        }
        onOpenProjectRequested: {
            root.openProjectRequestedCount += 1;
            root.probe.record("open-project-requested-count", root.openProjectRequestedCount.toString());
        }
    }

    Component.onCompleted: {
        root.probe.record("manage-connections-text", emptyState.manageConnectionsAction.text);
        root.probe.record("manage-connections-enabled", emptyState.manageConnectionsAction.enabled ? "true" : "false");
        root.probe.record("import-text", emptyState.importAction.text);
        root.probe.record("import-enabled", emptyState.importAction.enabled ? "true" : "false");
        root.probe.record("open-project-text", emptyState.openProjectAction.text);
        root.probe.record("open-project-enabled", emptyState.openProjectAction.enabled ? "true" : "false");
        root.probe.record("manage-connections-requested-count", root.manageConnectionsRequestedCount.toString());
        root.probe.record("import-requested-count", root.importRequestedCount.toString());
        root.probe.record("open-project-requested-count", root.openProjectRequestedCount.toString());

        // Proves the click path all the way through: `Action.trigger()` is
        // the same documented entry point a bound `Button { action: ... }`'s
        // own click ultimately calls internally, so this exercises the real
        // `onTriggered` handlers declared inside the real, shipped
        // `WorkspaceEmptyState.qml`.
        emptyState.manageConnectionsAction.trigger();
        emptyState.importAction.trigger();
        emptyState.openProjectAction.trigger();
    }
}
"#;

/// Reads back `key` from `probe`, panicking with a clear message if nothing
/// was ever recorded under it.
fn recorded(probe: &mut cxx::UniquePtr<QmlSmokeProbe>, key: &str) -> String {
    probe
        .pin_mut()
        .recorded(key)
        .unwrap_or_else(|| panic!("probe never recorded a value for {key:?}"))
}

#[test]
fn the_empty_state_offers_exactly_the_three_entry_actions_with_manage_connections_and_import_wired()
{
    // SAFETY: see `crates/ui/tests/i18n_qml_smoke.rs`'s own identical
    // `QT_QPA_PLATFORM` note — one `#[test]` in this file, one process under
    // `cargo-nextest` (TESTING.md's primary runner) regardless.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut translation_bridge = configured_translation_bridge();
    let mut probe = QmlSmokeProbe::new();

    let mut app = QGuiApplication::new();
    let Some(app) = app.as_mut() else {
        panic!("QGuiApplication::new() returned a null pointer under the offscreen platform");
    };
    let _app = app; // keep the application object alive for the engine below

    let mut engine = QQmlApplicationEngine::new();
    let Some(mut engine) = engine.as_mut() else {
        panic!("QQmlApplicationEngine::new() returned a null pointer");
    };

    let mut initial_properties = QMap::<QMapPair_QString_QVariant>::default();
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
        &QByteArray::from(TEST_DOCUMENT_QML.as_bytes()),
        &QUrl::from("file:///workspace_empty_state_test.qml"),
    );
    assert!(
        *loaded.lock().unwrap(),
        "the QML test document failed to load — see stderr above for the QML engine's own \
         diagnostic"
    );

    // --- All three actions render the real, shipped catalog text ----------
    assert_eq!(
        recorded(&mut probe, "manage-connections-text"),
        translation_bridge
            .pin_mut()
            .tr(&QString::from(
                "workspace-empty-state-manage-connections-button"
            ))
            .to_string()
    );
    assert_eq!(
        recorded(&mut probe, "import-text"),
        translation_bridge
            .pin_mut()
            .tr(&QString::from("workspace-empty-state-import-button"))
            .to_string()
    );
    assert_eq!(
        recorded(&mut probe, "open-project-text"),
        translation_bridge
            .pin_mut()
            .tr(&QString::from("workspace-empty-state-open-project-button"))
            .to_string()
    );

    // --- All three entry actions are wired (project-save-load task 14
    // enabled Open a project) ---------------------------------------------
    assert_eq!(recorded(&mut probe, "manage-connections-enabled"), "true");
    assert_eq!(recorded(&mut probe, "import-enabled"), "true");
    assert_eq!(recorded(&mut probe, "open-project-enabled"), "true");

    // --- Triggering each action fires its own signal exactly once ---------
    assert_eq!(
        recorded(&mut probe, "manage-connections-requested-count"),
        "1"
    );
    assert_eq!(recorded(&mut probe, "import-requested-count"), "1");
    assert_eq!(recorded(&mut probe, "open-project-requested-count"), "1");
}
