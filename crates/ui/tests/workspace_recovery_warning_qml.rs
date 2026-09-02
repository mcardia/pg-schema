//! The recovery-warning auto-open regression fix's QML test: a cross-
//! feature fix, ordered directly by the operator (not a `specs/*/tasks.md`
//! item), for a regression `specs/reverse-engineering/tasks.md` task 20
//! introduced in already-shipped `connection-management` behavior. Before
//! task 20, `ConnectionManager.qml` (with its own `Component.onCompleted`
//! `takeRecoveryWarning` read) was `main.qml`'s only, always-mounted
//! content, so the corrupt-`connections.json` recovery warning
//! (`specs/connection-management/spec.md`'s persistence exception; `docs/
//! reference/app-config.md`'s shared corrupt-file-recovery rule) was
//! always visible at startup. Task 20 re-hosted `ConnectionManager.qml`
//! behind `ConnectionsDialog.qml`'s `Loader { active: root.visible }` —
//! lazily instantiated only once the user opens Database > Connections —
//! so a user who never opened it, in a given session, never saw the
//! warning. This test proves the fix: `main.qml`'s own top level now peeks
//! (non-consuming) at `DefinitionsModel::hasRecoveryWarning` and
//! auto-opens `connectionsDialog` when a warning is pending, so the
//! warning still reaches the user without a manual click, while a session
//! with nothing pending behaves exactly as before (dialog stays closed).
//!
//! Loads the real, shipped `crates/ui/qml/main.qml` through the same
//! `Loader.setSource` wrapper-document technique
//! `crates/ui/tests/workspace_shell_qml.rs` established (see that file's
//! own module doc for the full rationale) — not an ad hoc mimic. Unlike
//! that file, this one supplies a **`configure`d, `load`ed**
//! `DefinitionsModel` over a real `adapter_config::JsonDefinitionStore` (a
//! corrupt-file recovery is that adapter's own behavior — this crate's own
//! `#[cfg(test)]`-only fakes, `crate::test_support`, are invisible to an
//! integration test target and never reproduce it anyway), so both
//! scenarios below exercise the real recovery path end to end, not a
//! scripted double. `main.qml`'s new `connectionsDialogVisible` property
//! alias (added by this same fix) is what makes the re-hosted dialog's
//! open state observable here without an `objectName`-based lookup — see
//! that property's own doc in `main.qml` for why it exists.
//!
//! One `#[test]` in this file, both scenarios run sequentially inside it,
//! sharing a single `QGuiApplication` but each building its own
//! `QQmlApplicationEngine`/tempdir/bridges — mirrors
//! `crates/ui/tests/workspace_shell_qml.rs`'s own "one process under
//! cargo-nextest regardless" rationale for the `QT_QPA_PLATFORM` env var,
//! while still covering both the pending-warning and no-warning cases in
//! one process.

use std::sync::{Arc, Mutex};

use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString,
    QUrl,
};

use adapter_config::JsonDefinitionStore;
use pg_schema_core::connection::{DefinitionId, DefinitionsCollection};
use pg_schema_core::ports::{DefinitionStore, Secret, SecretStore, SecretStoreError};
use ui::connection_manager::qobject::ConnectionManagerBridge;
use ui::definitions_model::qobject::DefinitionsModel;
use ui::edit_session_bridge::qobject::EditSessionBridge;
use ui::i18n::bridge_state::LanguageOverridePersister;
use ui::i18n::catalog::{CatalogRegistry, shipped_catalogs};
use ui::i18n::resolver::Resolver;
use ui::i18n::selector::LanguageOverride;
use ui::i18n_bridge::qobject::TranslationBridge;
use ui::import_wizard::qobject::ImportWizardBridge;
use ui::project_bridge::qobject::ProjectBridge;
use ui::qml_smoke_probe::qobject::QmlSmokeProbe;
use ui::qml_test_qobject_variant::qobject_to_qvariant;
use ui::undo_bridge::qobject::UndoHistoryBridge;
use ui::workspace_model::qobject::WorkspaceModel;

/// A no-op sink — mirrors `crates/ui/tests/workspace_shell_qml.rs`'s own
/// identically-named/identically-justified fixture.
struct NoopPersister;

impl LanguageOverridePersister for NoopPersister {
    fn persist(&self, _override_: &LanguageOverride) {}
}

/// Builds a real, `configure`d `TranslationBridge` over the real shipped
/// catalogs — duplicated per this crate's own established convention
/// (`crates/ui/tests/workspace_shell_qml.rs`'s own identically-shaped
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

/// A `SecretStore` that is always unavailable. Neither scenario below ever
/// exercises credential storage: `ConnectionManager.qml`'s own
/// `Component.onCompleted` and property initializers only ever touch
/// `definitionsModel`, and `ConnectionEditorForm.qml`'s `onEditingRowChanged`
/// only calls into `connectionManagerBridge` once a row is selected, which
/// never happens here (`editingRow` stays at its default `null`) — so the
/// simplest, always-failing implementation is enough to satisfy
/// `DefinitionsModelState::new`'s type signature.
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

/// Builds a real, `configure`d and `load`ed `DefinitionsModel` over a real
/// `adapter_config::JsonDefinitionStore` rooted at `dir` — a genuine
/// corrupt-file recovery if `dir` already holds a corrupt `connections.json`
/// (the caller writes one first), a genuine clean load otherwise.
fn configured_definitions_model(dir: &std::path::Path) -> cxx::UniquePtr<DefinitionsModel> {
    let secrets: Arc<dyn SecretStore> = Arc::new(AlwaysUnavailableSecretStore);
    let store: Arc<dyn DefinitionStore> = Arc::new(JsonDefinitionStore::new(dir));
    let collection = Arc::new(Mutex::new(DefinitionsCollection::new()));

    let mut model = DefinitionsModel::new();
    model.pin_mut().configure(secrets, store, collection);
    model.pin_mut().load();
    model
}

/// The wrapper document: `Loader.setSource`s the real, shipped `main.qml`
/// over the real bridges handed in, then reports the loaded window's
/// re-hosted Connections dialog open state through `probe.record(...)`
/// once the `Loader` reports `Ready` — mirrors
/// `crates/ui/tests/workspace_shell_qml.rs`'s own `WRAPPER_QML`, but reads
/// `window.connectionsDialogVisible` (this same fix's own new property
/// alias) instead of that file's menu-bar/second-dialog probes, since this
/// test's only concern is whether the *real*, mounted dialog auto-opened.
const WRAPPER_QML: &str = r#"
import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

Item {
    id: root

    required property DefinitionsModel definitionsModel
    required property ConnectionManagerBridge connectionManagerBridge
    required property TranslationBridge translationBridge
    required property UndoHistoryBridge undoHistoryBridge
    required property ImportWizardBridge importWizardBridge
    required property WorkspaceModel workspaceModel
    required property ProjectBridge projectBridge
    required property EditSessionBridge editSessionBridge
    required property QmlSmokeProbe probe

    Loader {
        id: shellLoader

        onStatusChanged: {
            if (shellLoader.status !== Loader.Ready) {
                return;
            }
            const window = shellLoader.item;
            root.probe.record("connections-dialog-visible", window.connectionsDialogVisible ? "true" : "false");
        }
    }

    Component.onCompleted: {
        shellLoader.setSource("qrc:/qt/qml/PgSchema/ConnectionManagement/qml/main.qml", {
            "definitionsModel": root.definitionsModel,
            "connectionManagerBridge": root.connectionManagerBridge,
            "translationBridge": root.translationBridge,
            "undoHistoryBridge": root.undoHistoryBridge,
            "importWizardBridge": root.importWizardBridge,
            "workspaceModel": root.workspaceModel,
            "projectBridge": root.projectBridge,
            "editSessionBridge": root.editSessionBridge
        });
    }
}
"#;

/// Reads back `key` from `probe`, panicking with a clear message if nothing
/// was ever recorded under it — mirrors
/// `crates/ui/tests/workspace_shell_qml.rs`'s own `recorded` helper.
fn recorded(probe: &mut cxx::UniquePtr<QmlSmokeProbe>, key: &str) -> String {
    probe
        .pin_mut()
        .recorded(key)
        .unwrap_or_else(|| panic!("probe never recorded a value for {key:?}"))
}

#[test]
fn a_pending_recovery_warning_auto_opens_the_connections_dialog_and_a_clean_load_does_not() {
    // SAFETY: see `crates/ui/tests/workspace_shell_qml.rs`'s own identical
    // `QT_QPA_PLATFORM` note — one `#[test]` in this file, one process
    // under `cargo-nextest` (TESTING.md's primary runner) regardless.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut app = QGuiApplication::new();
    let Some(app) = app.as_mut() else {
        panic!("QGuiApplication::new() returned a null pointer under the offscreen platform");
    };
    let _app = app; // keep the application object alive for both scenarios below

    // --- Scenario 1: a pending recovery warning auto-opens the dialog -----

    let tmp_corrupt = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp_corrupt.path().join("connections.json"),
        b"not valid json",
    )
    .unwrap();
    let mut definitions_model_corrupt = configured_definitions_model(tmp_corrupt.path());

    let mut translation_bridge_1 = configured_translation_bridge();
    let mut undo_bridge_1 = UndoHistoryBridge::new();
    let mut connection_manager_bridge_1 = ConnectionManagerBridge::new();
    // Deliberately unconfigured -- mirrors `connection_manager_bridge_1`
    // above: neither `main.qml`'s own auto-open logic nor this scenario's
    // assertions ever touch it.
    let mut import_wizard_bridge_1 = ImportWizardBridge::new();
    let mut workspace_model_1 = WorkspaceModel::new();
    let mut project_bridge_1 = ProjectBridge::new();
    let mut edit_session_bridge_1 = EditSessionBridge::new();
    let mut probe_1 = QmlSmokeProbe::new();

    let mut engine_1 = QQmlApplicationEngine::new();
    let Some(mut engine_1) = engine_1.as_mut() else {
        panic!("QQmlApplicationEngine::new() returned a null pointer");
    };

    let mut initial_properties_1 = QMap::<QMapPair_QString_QVariant>::default();
    initial_properties_1.insert(
        QString::from("definitionsModel"),
        qobject_to_qvariant(definitions_model_corrupt.pin_mut().upcast_pin()),
    );
    initial_properties_1.insert(
        QString::from("connectionManagerBridge"),
        qobject_to_qvariant(connection_manager_bridge_1.pin_mut().upcast_pin()),
    );
    initial_properties_1.insert(
        QString::from("translationBridge"),
        qobject_to_qvariant(translation_bridge_1.pin_mut().upcast_pin()),
    );
    initial_properties_1.insert(
        QString::from("undoHistoryBridge"),
        qobject_to_qvariant(undo_bridge_1.pin_mut().upcast_pin()),
    );
    initial_properties_1.insert(
        QString::from("importWizardBridge"),
        qobject_to_qvariant(import_wizard_bridge_1.pin_mut().upcast_pin()),
    );
    initial_properties_1.insert(
        QString::from("workspaceModel"),
        qobject_to_qvariant(workspace_model_1.pin_mut().upcast_pin()),
    );
    initial_properties_1.insert(
        QString::from("projectBridge"),
        qobject_to_qvariant(project_bridge_1.pin_mut().upcast_pin()),
    );
    initial_properties_1.insert(
        QString::from("editSessionBridge"),
        qobject_to_qvariant(edit_session_bridge_1.pin_mut().upcast_pin()),
    );
    initial_properties_1.insert(
        QString::from("probe"),
        qobject_to_qvariant(probe_1.pin_mut().upcast_pin()),
    );
    engine_1
        .as_mut()
        .set_initial_properties(&initial_properties_1);

    let loaded_1 = Arc::new(Mutex::new(false));
    let loaded_1_flag = Arc::clone(&loaded_1);
    let _guard_1 = engine_1
        .as_mut()
        .on_object_created(move |_engine, qobject, _url| {
            *loaded_1_flag.lock().unwrap() = !qobject.is_null();
        });
    engine_1.as_mut().load_data(
        &QByteArray::from(WRAPPER_QML.as_bytes()),
        &QUrl::from("file:///workspace_recovery_warning_wrapper_1.qml"),
    );
    assert!(
        *loaded_1.lock().unwrap(),
        "the wrapper QML test document failed to load — see stderr above for the QML engine's \
         own diagnostic"
    );

    assert_eq!(
        recorded(&mut probe_1, "connections-dialog-visible"),
        "true",
        "a pending recovery warning must auto-open the Connections dialog"
    );

    // The real display path (`ConnectionManager.qml`'s own
    // `Component.onCompleted`/`takeRecoveryWarning`) must already have run
    // synchronously as a side effect of the dialog opening (`main.qml`'s
    // own doc explains why `Loader.sourceComponent` instantiation is
    // synchronous here): this proves the warning was actually consumed by
    // the real, one-shot display site — not silently dropped by this fix's
    // own peek (`hasRecoveryWarning` never drains it, so it alone could
    // never explain this being empty) and not left pending forever either.
    let second_read = definitions_model_corrupt.pin_mut().take_recovery_warning();
    assert!(
        second_read.is_empty(),
        "ConnectionManager.qml's own Component.onCompleted must already have drained the \
         warning by the time the dialog is visible; got {second_read:?}"
    );

    // --- Scenario 2: no pending warning behaves exactly as today ----------

    let tmp_clean = tempfile::tempdir().unwrap();
    let mut definitions_model_clean = configured_definitions_model(tmp_clean.path());

    let mut translation_bridge_2 = configured_translation_bridge();
    let mut undo_bridge_2 = UndoHistoryBridge::new();
    let mut connection_manager_bridge_2 = ConnectionManagerBridge::new();
    // See scenario 1's identical `import_wizard_bridge_1` doc.
    let mut import_wizard_bridge_2 = ImportWizardBridge::new();
    let mut workspace_model_2 = WorkspaceModel::new();
    let mut project_bridge_2 = ProjectBridge::new();
    let mut edit_session_bridge_2 = EditSessionBridge::new();
    let mut probe_2 = QmlSmokeProbe::new();

    let mut engine_2 = QQmlApplicationEngine::new();
    let Some(mut engine_2) = engine_2.as_mut() else {
        panic!("QQmlApplicationEngine::new() returned a null pointer");
    };

    let mut initial_properties_2 = QMap::<QMapPair_QString_QVariant>::default();
    initial_properties_2.insert(
        QString::from("definitionsModel"),
        qobject_to_qvariant(definitions_model_clean.pin_mut().upcast_pin()),
    );
    initial_properties_2.insert(
        QString::from("connectionManagerBridge"),
        qobject_to_qvariant(connection_manager_bridge_2.pin_mut().upcast_pin()),
    );
    initial_properties_2.insert(
        QString::from("translationBridge"),
        qobject_to_qvariant(translation_bridge_2.pin_mut().upcast_pin()),
    );
    initial_properties_2.insert(
        QString::from("undoHistoryBridge"),
        qobject_to_qvariant(undo_bridge_2.pin_mut().upcast_pin()),
    );
    initial_properties_2.insert(
        QString::from("importWizardBridge"),
        qobject_to_qvariant(import_wizard_bridge_2.pin_mut().upcast_pin()),
    );
    initial_properties_2.insert(
        QString::from("workspaceModel"),
        qobject_to_qvariant(workspace_model_2.pin_mut().upcast_pin()),
    );
    initial_properties_2.insert(
        QString::from("projectBridge"),
        qobject_to_qvariant(project_bridge_2.pin_mut().upcast_pin()),
    );
    initial_properties_2.insert(
        QString::from("editSessionBridge"),
        qobject_to_qvariant(edit_session_bridge_2.pin_mut().upcast_pin()),
    );
    initial_properties_2.insert(
        QString::from("probe"),
        qobject_to_qvariant(probe_2.pin_mut().upcast_pin()),
    );
    engine_2
        .as_mut()
        .set_initial_properties(&initial_properties_2);

    let loaded_2 = Arc::new(Mutex::new(false));
    let loaded_2_flag = Arc::clone(&loaded_2);
    let _guard_2 = engine_2
        .as_mut()
        .on_object_created(move |_engine, qobject, _url| {
            *loaded_2_flag.lock().unwrap() = !qobject.is_null();
        });
    engine_2.as_mut().load_data(
        &QByteArray::from(WRAPPER_QML.as_bytes()),
        &QUrl::from("file:///workspace_recovery_warning_wrapper_2.qml"),
    );
    assert!(
        *loaded_2.lock().unwrap(),
        "the wrapper QML test document failed to load — see stderr above for the QML engine's \
         own diagnostic"
    );

    assert_eq!(
        recorded(&mut probe_2, "connections-dialog-visible"),
        "false",
        "with no pending recovery warning, the Connections dialog must stay closed -- no \
         spurious auto-open"
    );
}
