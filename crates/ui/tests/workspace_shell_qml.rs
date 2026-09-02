//! The workspace shell's QML test (`specs/reverse-engineering/tasks.md`
//! task 20, plan.md's own "`ui` bridge + QML" test-strategy row): proves
//! spec.md's "Workspace shell" acceptance criteria — "the menu bar carries
//! the Project, Edit, and Database menus with the standard shortcuts active
//! for the features present ... entries whose feature has not landed yet
//! are absent, not disabled" — through a real, offscreen
//! `QQmlApplicationEngine` loading the actual shipped
//! `crates/ui/qml/main.qml` document, not an ad hoc mimic of it (mirrors
//! `crates/ui/tests/undo_redo_shortcuts_qml.rs`'s own precedent for loading
//! a real, shipped component rather than reimplementing its shape here).
//!
//! ## Why a `Loader` instead of loading `main.qml` as the engine's own root
//!
//! `main.qml` is the application's root document, loaded directly by
//! `crates/app/src/main.rs` via `QQmlApplicationEngine::load()`. This test
//! instead loads a small wrapper document (mirrors
//! `crates/ui/tests/undo_redo_shortcuts_qml.rs`'s own `OUTSIDE_TEXT_FIELD_QML`/
//! `INSIDE_TEXT_FIELD_QML` wrapper strategy) that `Loader.setSource(...)`s
//! the real `main.qml` from its shipped `qrc:` path, passing the same four
//! real bridge instances `crates/app/src/main.rs`'s own composition root
//! hands it via `set_initial_properties` — `Loader.setSource(url,
//! properties)` is the documented mechanism for satisfying a dynamically
//! loaded root's `required property`s that `set_initial_properties` itself
//! only applies to the *engine's own* root object, not to a `Loader`'s.
//!
//! ## Reaching the real menu bar without `objectName`
//!
//! `MenuBar`/`Menu`/`MenuItem` are reached entirely through their own
//! public, documented Qt Quick Controls API — `ApplicationWindow.menuBar`,
//! `MenuBar.count`/`menuAt(index)`, `Menu.count`/`itemAt(index)`,
//! `MenuItem.text`/`.enabled`/`.action` — never through `objectName`-based
//! `QObject::findChild` (which this project's QML never sets,
//! `crates/ui/tests/i18n_qml_smoke.rs`'s own module doc). This is why the
//! menu bar's own structure is provable against the real, shipped document
//! while `WorkspaceEmptyState.qml`'s internal buttons are instead tested in
//! their own file, directly, through *its* public `Action` properties
//! (`crates/ui/tests/workspace_empty_state_qml.rs`) — `main.qml` parents
//! `WorkspaceEmptyState`/`ConnectionsDialog` with no externally reachable
//! `id`, the same "no objectName" constraint `i18n_qml_smoke.rs` already
//! documents for `SettingsDialog.qml`'s own nested `ComboBox`.
//!
//! ## `ConnectionsDialog` is tested here too, directly, unopened
//!
//! `main.qml`'s own mounted `ConnectionsDialog` instance is unreachable for
//! the same "no objectName" reason above, so this test instead declares a
//! *second*, independent `ConnectionsDialog` instance directly in the
//! wrapper document (mirrors `WorkspaceEmptyState.qml`'s own test loading a
//! fresh instance of the real component rather than reaching into another
//! document's copy). It is asserted closed and correctly titled, but never
//! `.open()`ed: `definitionsModel`/`connectionManagerBridge` here are
//! deliberately **unconfigured** (`DefinitionsModel::new()`/
//! `ConnectionManagerBridge::new()` alone, no `.configure(...)`) — this
//! test's own concern is the shell's structure, not connection-management's
//! already-tested CRUD behavior, and `ConnectionsDialog.qml`'s own module
//! doc records exactly why opening it would need configured ports (its
//! `Loader { active: root.visible }` defers `ConnectionManager.qml`'s
//! `Component.onCompleted`/`secretStorePersistent` calls, both of which
//! panic on an unconfigured `DefinitionsModel` — `crates/ui/src/
//! definitions_model.rs`'s own `state()` `.expect(...)`).
//!
//! ## The empty-state-versus-loaded-workspace switch (task 22)
//!
//! `main.qml`'s own `schemaWorkspaceVisible` alias (`crates/ui/qml/main.qml`'s
//! own doc has the full switch mechanism) is read straight off the loaded
//! `main.qml` instance, once right after load and again through a change
//! handler wired to its own auto-generated `schemaWorkspaceVisibleChanged`
//! signal — the same "connect once, record on every change" idiom this
//! file's own `undoItem.enabledChanged.connect(...)` above already
//! establishes for a different bridge. Proves the real, shipped `visible:`
//! binding against `workspaceModel.hasModel` actually flips, live, once
//! this test calls the exact same `WorkspaceModel::set_model` method
//! `crate::import_wizard`'s own successful-import hand-off calls (that
//! hand-off itself is proven end to end by `crates/ui/tests/
//! import_wizard_qml.rs`'s own `scenario_success`) — this test's own
//! concern is only that the shell's own switch correctly reacts to the
//! bridge state, whatever populates it.

use std::sync::{Arc, Mutex};

use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString,
    QUrl,
};

use pg_schema_core::model::{EntityId, ObjectName, SchemaModel};
use pg_schema_core::workspace_state::{
    AggregateId, LayoutVersion, ModelVersion, Stamp, WorkspaceState,
};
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

/// A no-op sink — mirrors `crates/ui/tests/i18n_qml_smoke.rs`'s own
/// identically-named/identically-justified fixture: this test never drives a
/// settings-style override change, only the resolved active language, which
/// needs no persister attached.
struct NoopPersister;

impl LanguageOverridePersister for NoopPersister {
    fn persist(&self, _override_: &LanguageOverride) {}
}

/// Builds a real, `configure`d `TranslationBridge` over the real shipped
/// catalogs — mirrors `crates/ui/tests/i18n_qml_smoke.rs`'s own
/// `configured_bridge` (duplicated rather than shared across the crate
/// boundary, the same call every sibling QML test file already makes).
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

/// A `WorkspaceState` with one model aggregate at `stamp` — mirrors
/// `crates/ui/src/undo_bridge.rs`'s own test helper and
/// `crates/ui/tests/undo_redo_shortcuts_qml.rs`'s own identically-shaped,
/// identically-justified duplicate.
fn state(stamp: u64) -> WorkspaceState {
    WorkspaceState {
        model: ModelVersion::new().set(AggregateId::new("t1"), Stamp::new(stamp)),
        layout: LayoutVersion::new(),
    }
}

/// The wrapper document: `Loader.setSource`s the real, shipped `main.qml`
/// over the real bridges handed in as this document's own required
/// properties, then reports the loaded window's menu bar structure through
/// `probe.record(...)` once the `Loader` reports `Ready` — see the module
/// doc's "Why a `Loader`" and "Reaching the real menu bar" sections. Also
/// declares a second, independent, never-opened `ConnectionsDialog`
/// instance (see the module doc's own section on it).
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
            root.probe.record("window-title", window.title);

            const menuBar = window.menuBar;
            root.probe.record("menu-count", menuBar.count.toString());

            const projectMenu = menuBar.menuAt(0);
            root.probe.record("project-menu-title", projectMenu.title);
            root.probe.record("project-menu-count", projectMenu.count.toString());
            const openItem = projectMenu.itemAt(0);
            root.probe.record("open-text", openItem.text);
            root.probe.record("open-shortcut", openItem.action.shortcut.toString());
            const recentsItem = projectMenu.itemAt(1);
            root.probe.record("recents-title", recentsItem.title ? recentsItem.title : recentsItem.text);
            const saveItem = projectMenu.itemAt(2);
            root.probe.record("save-text", saveItem.text);
            root.probe.record("save-shortcut", saveItem.action.shortcut.toString());
            const saveAsItem = projectMenu.itemAt(3);
            root.probe.record("save-as-text", saveAsItem.text);
            const closeItem = projectMenu.itemAt(4);
            root.probe.record("close-text", closeItem.text);
            const quitItem = projectMenu.itemAt(6);
            root.probe.record("quit-text", quitItem.text);
            root.probe.record("quit-shortcut", quitItem.action.shortcut.toString());

            const editMenu = menuBar.menuAt(1);
            root.probe.record("edit-menu-title", editMenu.title);
            root.probe.record("edit-menu-count", editMenu.count.toString());
            const undoItem = editMenu.itemAt(0);
            const redoItem = editMenu.itemAt(1);
            root.probe.record("undo-text", undoItem.text);
            root.probe.record("undo-enabled", undoItem.enabled ? "true" : "false");
            root.probe.record("redo-text", redoItem.text);
            root.probe.record("redo-enabled", redoItem.enabled ? "true" : "false");
            undoItem.enabledChanged.connect(function () {
                root.probe.record("undo-enabled", undoItem.enabled ? "true" : "false");
            });
            redoItem.enabledChanged.connect(function () {
                root.probe.record("redo-enabled", redoItem.enabled ? "true" : "false");
            });

            const databaseMenu = menuBar.menuAt(2);
            root.probe.record("database-menu-title", databaseMenu.title);
            root.probe.record("database-menu-count", databaseMenu.count.toString());
            const connectionsItem = databaseMenu.itemAt(0);
            root.probe.record("connections-text", connectionsItem.text);
            const importItem = databaseMenu.itemAt(1);
            root.probe.record("import-text", importItem.text);

            root.probe.record("schema-workspace-visible", window.schemaWorkspaceVisible ? "true" : "false");
            window.schemaWorkspaceVisibleChanged.connect(function () {
                root.probe.record("schema-workspace-visible", window.schemaWorkspaceVisible ? "true" : "false");
            });
        }
    }

    ConnectionsDialog {
        id: connectionsDialogUnderTest

        definitionsModel: root.definitionsModel
        connectionManagerBridge: root.connectionManagerBridge
        translationBridge: root.translationBridge
    }

    Component.onCompleted: {
        root.probe.record("connections-dialog-title", connectionsDialogUnderTest.title);
        root.probe.record("connections-dialog-visible", connectionsDialogUnderTest.visible ? "true" : "false");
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
/// `crates/ui/tests/undo_redo_shortcuts_qml.rs`'s own `recorded` helper.
fn recorded(probe: &mut cxx::UniquePtr<QmlSmokeProbe>, key: &str) -> String {
    probe
        .pin_mut()
        .recorded(key)
        .unwrap_or_else(|| panic!("probe never recorded a value for {key:?}"))
}

#[test]
fn the_real_main_qml_carries_the_project_edit_and_database_menus_with_only_landed_entries() {
    // SAFETY: see `crates/ui/tests/i18n_qml_smoke.rs`'s own identical
    // `QT_QPA_PLATFORM` note — one `#[test]` in this file, one process under
    // `cargo-nextest` (TESTING.md's primary runner) regardless.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut translation_bridge = configured_translation_bridge();
    let mut undo_bridge = UndoHistoryBridge::new();
    let mut definitions_model = DefinitionsModel::new();
    let mut connection_manager_bridge = ConnectionManagerBridge::new();
    // Deliberately unconfigured, mirroring `definitions_model`/
    // `connection_manager_bridge` above (this file's own module doc): this
    // test's concern is the shell's structure, not the import wizard's own
    // already-tested behavior, and the Database menu's "Import…" entry only
    // needs `importWizardDialog.open()` to run, never any invokable that
    // would panic on an unconfigured `ImportWizardBridge`.
    let mut import_wizard_bridge = ImportWizardBridge::new();
    // Real, and (unlike the bridges above) needs no `configure()` step at
    // all (`crate::workspace_model`'s own "No `configure()` step" doc) —
    // this test mutates it directly below to prove the switch, mirroring
    // how it already mutates `undo_bridge` directly further down.
    let mut workspace_model = WorkspaceModel::new();
    let mut project_bridge = ProjectBridge::new();
    let mut edit_session_bridge = EditSessionBridge::new();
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
        QString::from("definitionsModel"),
        qobject_to_qvariant(definitions_model.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("connectionManagerBridge"),
        qobject_to_qvariant(connection_manager_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("translationBridge"),
        qobject_to_qvariant(translation_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("undoHistoryBridge"),
        qobject_to_qvariant(undo_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("importWizardBridge"),
        qobject_to_qvariant(import_wizard_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("workspaceModel"),
        qobject_to_qvariant(workspace_model.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("projectBridge"),
        qobject_to_qvariant(project_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("editSessionBridge"),
        qobject_to_qvariant(edit_session_bridge.pin_mut().upcast_pin()),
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
        &QUrl::from("file:///workspace_shell_wrapper.qml"),
    );
    assert!(
        *loaded.lock().unwrap(),
        "the wrapper QML test document failed to load — see stderr above for the QML engine's \
         own diagnostic"
    );

    // --- The re-hosted Connections dialog exists, is correctly titled, and
    // starts closed --------------------------------------------------------
    assert_eq!(
        recorded(&mut probe, "connections-dialog-title"),
        translation_bridge
            .pin_mut()
            .tr(&QString::from("workspace-connections-dialog-title"))
            .to_string()
    );
    assert_eq!(
        recorded(&mut probe, "connections-dialog-visible"),
        "false",
        "the Connections dialog must start closed"
    );

    // --- The window title is unchanged by this task's own refactor --------
    assert_eq!(
        recorded(&mut probe, "window-title"),
        translation_bridge
            .pin_mut()
            .tr(&QString::from("app-window-title"))
            .to_string()
    );

    // --- Exactly three menus, in Project / Edit / Database order ----------
    assert_eq!(recorded(&mut probe, "menu-count"), "3");
    assert_eq!(
        recorded(&mut probe, "project-menu-title"),
        translation_bridge
            .pin_mut()
            .tr(&QString::from("workspace-menu-project"))
            .to_string()
    );
    assert_eq!(
        recorded(&mut probe, "edit-menu-title"),
        translation_bridge
            .pin_mut()
            .tr(&QString::from("workspace-menu-edit"))
            .to_string()
    );
    assert_eq!(
        recorded(&mut probe, "database-menu-title"),
        translation_bridge
            .pin_mut()
            .tr(&QString::from("workspace-menu-database"))
            .to_string()
    );

    // --- Project: Open, Recents, Save, Save As, Close, separator, Quit ----
    assert_eq!(
        recorded(&mut probe, "project-menu-count"),
        "7",
        "Open, Recents, Save, Save As, Close, separator, Quit"
    );
    assert_eq!(
        recorded(&mut probe, "open-text"),
        translation_bridge
            .pin_mut()
            .tr(&QString::from("workspace-menu-project-open"))
            .to_string()
    );
    assert_eq!(recorded(&mut probe, "open-shortcut"), "Ctrl+O");
    assert_eq!(
        recorded(&mut probe, "recents-title"),
        translation_bridge
            .pin_mut()
            .tr(&QString::from("workspace-menu-project-recent"))
            .to_string()
    );
    assert_eq!(
        recorded(&mut probe, "save-text"),
        translation_bridge
            .pin_mut()
            .tr(&QString::from("workspace-menu-project-save"))
            .to_string()
    );
    assert_eq!(recorded(&mut probe, "save-shortcut"), "Ctrl+S");
    assert_eq!(
        recorded(&mut probe, "save-as-text"),
        translation_bridge
            .pin_mut()
            .tr(&QString::from("workspace-menu-project-save-as"))
            .to_string()
    );
    assert_eq!(
        recorded(&mut probe, "close-text"),
        translation_bridge
            .pin_mut()
            .tr(&QString::from("workspace-menu-project-close"))
            .to_string()
    );
    assert_eq!(
        recorded(&mut probe, "quit-text"),
        translation_bridge
            .pin_mut()
            .tr(&QString::from("workspace-menu-project-quit"))
            .to_string()
    );
    assert_eq!(recorded(&mut probe, "quit-shortcut"), "Ctrl+Q");

    // --- Edit: the real, mounted UndoRedoController -- both entries start
    // disabled against a fresh UndoHistoryBridge, and their labels are the
    // real undo-history catalog keys ------------------------------------
    assert_eq!(recorded(&mut probe, "edit-menu-count"), "2");
    assert_eq!(
        recorded(&mut probe, "undo-text"),
        translation_bridge
            .pin_mut()
            .tr(&QString::from("undo-menu-undo-label"))
            .to_string()
    );
    assert_eq!(recorded(&mut probe, "undo-enabled"), "false");
    assert_eq!(
        recorded(&mut probe, "redo-text"),
        translation_bridge
            .pin_mut()
            .tr(&QString::from("undo-menu-redo-label"))
            .to_string()
    );
    assert_eq!(recorded(&mut probe, "redo-enabled"), "false");

    // --- The mounted Edit menu is driven by the exact same
    // UndoHistoryBridge instance handed to main.qml -- not a decoupled copy:
    // committing through the Rust bridge directly must flip the real, live
    // MenuItem's own enabled state ------------------------------------------
    undo_bridge.pin_mut().commit(state(1));
    undo_bridge.pin_mut().commit(state(2));
    assert_eq!(
        recorded(&mut probe, "undo-enabled"),
        "true",
        "the mounted Edit menu must reflect the same, real UndoHistoryBridge instance"
    );
    assert_eq!(recorded(&mut probe, "redo-enabled"), "false");

    // --- Database: Connections... and Import... -- task 21 lands the
    // latter; generate-DDL/sync/drift-check (ddl-generation/live-sync, not
    // started) are still absent --------------------------------------------
    assert_eq!(
        recorded(&mut probe, "database-menu-count"),
        "2",
        "Connections... and Import... -- ddl-generation/live-sync have not landed yet"
    );
    assert_eq!(
        recorded(&mut probe, "connections-text"),
        translation_bridge
            .pin_mut()
            .tr(&QString::from("workspace-menu-database-connections"))
            .to_string()
    );
    assert_eq!(
        recorded(&mut probe, "import-text"),
        translation_bridge
            .pin_mut()
            .tr(&QString::from("workspace-menu-database-import"))
            .to_string()
    );

    // --- Empty-state-versus-loaded-workspace switch (task 22): starts
    // closed against a fresh, never-populated WorkspaceModel, then flips
    // live once the exact same bridge instance handed to main.qml is
    // populated -- mirrors the Edit-menu proof above, over a different
    // bridge (module doc's own "The empty-state-versus-loaded-workspace
    // switch" section) -----------------------------------------------------
    assert_eq!(
        recorded(&mut probe, "schema-workspace-visible"),
        "false",
        "the loaded-workspace surface must start hidden behind the pre-import empty state"
    );
    workspace_model.pin_mut().set_model(vec![SchemaModel::new(
        EntityId::new("sch_hr").unwrap(),
        ObjectName::new("hr").unwrap(),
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
    )]);
    assert_eq!(
        recorded(&mut probe, "schema-workspace-visible"),
        "true",
        "the mounted switch must reflect the same, real WorkspaceModel instance, live"
    );
}
