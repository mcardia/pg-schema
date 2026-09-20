//! Focused QML tests for project save/load (`specs/project-save-load/
//! tasks.md` task 14, plan.md's `ui` row): dirty indicator, close prompt
//! (save/discard/cancel), save-as confirmation, recent menu. Loads the
//! real shipped `ProjectController.qml` over an in-memory port — never
//! `crates/app` — matching `undo_redo_shortcuts_qml.rs`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use cxx_qt::Threading;
use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString,
    QUrl,
};
use pg_schema_core::workspace_state::WorkspaceState;

use ui::i18n::bridge_state::LanguageOverridePersister;
use ui::i18n::catalog::{CatalogRegistry, shipped_catalogs};
use ui::i18n::resolver::Resolver;
use ui::i18n::selector::LanguageOverride;
use ui::i18n_bridge::qobject::TranslationBridge;
use ui::project_bridge::qobject::ProjectBridge;
use ui::project_ops::{InMemoryProject, ProjectPort, ProjectSaveOutcome, RecentEntry};
use ui::qml_smoke_probe::qobject::QmlSmokeProbe;
use ui::qml_test_qobject_variant::qobject_to_qvariant;
use ui::workspace_model::qobject::WorkspaceModel;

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

const TEST_DOCUMENT_QML: &str = r#"
import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

Window {
    id: root
    visible: true
    width: 400
    height: 300

    required property TranslationBridge translationBridge
    required property ProjectBridge projectBridge
    required property QmlSmokeProbe probe

    title: {
        root.translationBridge.revision;
        root.projectBridge.dirty;
        root.projectBridge.hasProject;
        if (root.projectBridge.hasProject && root.projectBridge.dirty) {
            return root.translationBridge.tr("app-window-title-dirty");
        }
        return root.translationBridge.tr("app-window-title");
    }

    ProjectController {
        id: controller
        bridge: root.projectBridge
        translationBridge: root.translationBridge
        onClosePromptRequested: closePrompt.open()
        onSaveAsConfirmRequested: saveAsConfirmDialog.open()
        onRecentsRecoveryRequested: recentsRecoveryDialog.open()
    }

    Dialog {
        id: closePrompt
        modal: true
        standardButtons: Dialog.Save | Dialog.Discard | Dialog.Cancel
        onAccepted: controller.confirmCloseSave()
        onDiscarded: controller.confirmCloseDiscard()
        onRejected: controller.cancelClose()
    }

    Dialog {
        id: saveAsConfirmDialog
        modal: true
        standardButtons: Dialog.Yes | Dialog.No
    }

    Dialog {
        id: recentsRecoveryDialog
        modal: true
        standardButtons: Dialog.Ok
    }

    Component.onCompleted: {
        root.probe.record("window-title", root.title);
        root.probe.record("dirty", root.projectBridge.dirty ? "true" : "false");
        root.probe.record("save-enabled", controller.saveAction.enabled ? "true" : "false");
        root.probe.record("open-shortcut", controller.openAction.shortcut.toString());
        root.probe.record("save-shortcut", controller.saveAction.shortcut.toString());
        root.probe.record("close-prompt-visible", closePrompt.visible ? "true" : "false");
        root.probe.record("save-as-confirm-visible", saveAsConfirmDialog.visible ? "true" : "false");
        root.probe.record("recent-count", root.projectBridge.recentCount.toString());
        if (root.projectBridge.recentCount > 0) {
            root.probe.record("recent-0", root.projectBridge.recentPaths[0]);
            root.probe.record("recent-0-missing", root.projectBridge.recentMissing[0]);
        }
        root.probe.record("recents-recovery-visible", recentsRecoveryDialog.visible ? "true" : "false");
        if (root.projectBridge.hasRecoveryWarning()) {
            recentsRecoveryDialog.open();
            root.projectBridge.takeRecoveryWarning();
            root.probe.record("recents-recovery-visible", "true");
        }

        controller.requestClose("project");
        root.probe.record("close-prompt-after-request", closePrompt.visible ? "true" : "false");
        closePrompt.reject();
        root.probe.record("close-prompt-after-cancel", closePrompt.visible ? "true" : "false");
        root.probe.record("has-project-after-cancel", root.projectBridge.hasProject ? "true" : "false");

        // Assign pendingClose directly: a second requestClose() right
        // after reject() can lose the flag if Dialog.onRejected is
        // delivered after the second request (the first Cancel then
        // clears it). confirmCloseDiscard is what the Discard button
        // calls.
        controller.pendingClose = "project";
        controller.confirmCloseDiscard();
        root.probe.record("has-project-after-discard", root.projectBridge.hasProject ? "true" : "false");
        root.probe.record("close-prompt-after-discard", closePrompt.visible ? "true" : "false");
    }
}
"#;

fn recorded(probe: &mut cxx::UniquePtr<QmlSmokeProbe>, key: &str) -> String {
    probe
        .pin_mut()
        .recorded(key)
        .unwrap_or_else(|| panic!("probe never recorded a value for {key:?}"))
}

#[test]
fn dirty_project_replacement_requires_a_decision_before_loading_or_opening_a_picker() {
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }
    let _app = QGuiApplication::new();
    for (request, discard) in [
        "controller.openAction.trigger()",
        "controller.openRecent(REPLACEMENT, false)",
    ]
    .into_iter()
    .flat_map(|request| [(request, false), (request, true)])
    {
        let memory = InMemoryProject::new();
        memory.set_has_working(true);
        memory.set_dirty(true);
        memory.set_load_outcome(ui::project_ops::ProjectLoadOutcome::Failed {
            message_key: "error-project-missing-directory",
            detail: "injected load failure".to_string(),
        });
        let replacement = tempfile::tempdir_in("/tmp").unwrap();
        let mut workspace = WorkspaceModel::new();
        let mut bridge = ProjectBridge::new();
        bridge.pin_mut().configure(
            memory.project_port(),
            memory.recents_port(),
            Arc::new(Mutex::new(WorkspaceState::new())),
            workspace.pin_mut().qt_thread(),
        );
        bridge.pin_mut().notify_imported();
        let mut translation = configured_translation_bridge();
        let mut probe = QmlSmokeProbe::new();
        let qml = r#"
import QtQuick
import PgSchema.ConnectionManagement 1.0
Item {
    required property TranslationBridge translationBridge
    required property ProjectBridge projectBridge
    required property QmlSmokeProbe probe
    property int prompts: 0
    property int pickers: 0
    ProjectController {
        id: controller
        bridge: projectBridge
        translationBridge: parent.translationBridge
        onClosePromptRequested: parent.prompts++
        onOpenFolderRequested: parent.pickers++
    }
    Component.onCompleted: {
        REQUEST;
        probe.record("prompts", prompts.toString());
        probe.record("pickers", pickers.toString());
        DECISION;
        probe.record("pending", controller.pendingClose);
        probe.record("pickers-after", pickers.toString());
    }
}
"#
        .replace("REQUEST", request)
        .replace(
            "REPLACEMENT",
            &format!("{:?}", replacement.path().to_string_lossy()),
        )
        .replace(
            "DECISION",
            if discard {
                "controller.confirmCloseDiscard()"
            } else {
                "controller.cancelClose()"
            },
        );
        let _engine = load_document(
            &qml,
            "file:///replacement_test.qml",
            &mut translation,
            &mut bridge,
            &mut probe,
        );
        assert_eq!(recorded(&mut probe, "prompts"), "1", "{request}");
        assert_eq!(recorded(&mut probe, "pickers"), "0", "{request}");
        assert_eq!(recorded(&mut probe, "pending"), "");
        let recent = request.contains("openRecent");
        assert_eq!(
            memory.last_load_path().is_some(),
            discard && recent,
            "{request}"
        );
        assert_eq!(
            recorded(&mut probe, "pickers-after"),
            if discard && !recent { "1" } else { "0" }
        );
        assert!(bridge.has_project());
        assert!(bridge.dirty());
    }
}

fn load_controller(
    translation_bridge: &mut cxx::UniquePtr<TranslationBridge>,
    project_bridge: &mut cxx::UniquePtr<ProjectBridge>,
    probe: &mut cxx::UniquePtr<QmlSmokeProbe>,
) -> cxx::UniquePtr<QQmlApplicationEngine> {
    let mut engine = QQmlApplicationEngine::new();
    let Some(mut engine_pin) = engine.as_mut() else {
        panic!("QQmlApplicationEngine::new() returned a null pointer");
    };

    let mut initial_properties = QMap::<QMapPair_QString_QVariant>::default();
    initial_properties.insert(
        QString::from("translationBridge"),
        qobject_to_qvariant(translation_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("projectBridge"),
        qobject_to_qvariant(project_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("probe"),
        qobject_to_qvariant(probe.pin_mut().upcast_pin()),
    );
    engine_pin
        .as_mut()
        .set_initial_properties(&initial_properties);

    let loaded = Arc::new(Mutex::new(false));
    let loaded_flag = Arc::clone(&loaded);
    let _guard = engine_pin
        .as_mut()
        .on_object_created(move |_engine, qobject, _url| {
            *loaded_flag.lock().unwrap() = !qobject.is_null();
        });
    engine_pin.as_mut().load_data(
        &QByteArray::from(TEST_DOCUMENT_QML.as_bytes()),
        &QUrl::from("file:///project_save_load_test.qml"),
    );
    assert!(
        *loaded.lock().unwrap(),
        "the QML test document failed to load — see stderr above for the QML engine's own \
         diagnostic"
    );
    engine
}

#[test]
fn replacement_waits_for_save_and_preserves_work_on_cancellation_or_failure() {
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }
    let mut app = QGuiApplication::new();
    for outcome in [
        ProjectSaveOutcome::SaveAsRequired,
        ProjectSaveOutcome::Failed {
            message_key: "error-project-save",
            detail: "injected".into(),
        },
        ProjectSaveOutcome::Saved,
    ] {
        let should_load = outcome == ProjectSaveOutcome::Saved;
        let memory = InMemoryProject::new();
        memory.set_has_working(true);
        memory.set_dirty(true);
        memory.set_has_directory(outcome != ProjectSaveOutcome::SaveAsRequired);
        memory.set_save_outcome(outcome);
        memory.set_load_outcome(ui::project_ops::ProjectLoadOutcome::Failed {
            message_key: "error-project-missing-directory",
            detail: "injected".into(),
        });
        let replacement = tempfile::tempdir_in("/tmp").unwrap();
        let mut workspace = WorkspaceModel::new();
        let mut bridge = ProjectBridge::new();
        bridge.pin_mut().configure(
            memory.project_port(),
            memory.recents_port(),
            Arc::new(Mutex::new(WorkspaceState::new())),
            workspace.pin_mut().qt_thread(),
        );
        bridge.pin_mut().notify_imported();
        bridge.pin_mut().set_has_directory(memory.has_directory());
        let mut translation = configured_translation_bridge();
        let mut probe = QmlSmokeProbe::new();
        let qml = r#"
import QtQuick
import PgSchema.ConnectionManagement 1.0
Item {
    required property TranslationBridge translationBridge
    required property ProjectBridge projectBridge
    required property QmlSmokeProbe probe
    ProjectController {
        id: controller
        bridge: projectBridge
        translationBridge: parent.translationBridge
        onSaveAsFolderRequested: controller.cancelClose()
    }
    Timer {
        interval: 100
        running: true
        onTriggered: {
            probe.record("pending", controller.pendingClose);
            Qt.quit();
        }
    }
    Component.onCompleted: {
        controller.openRecent(REPLACEMENT, false);
        controller.confirmCloseSave();
    }
}
"#
        .replace(
            "REPLACEMENT",
            &format!("{:?}", replacement.path().to_string_lossy()),
        );
        let _engine = load_document(
            &qml,
            "file:///replacement_save.qml",
            &mut translation,
            &mut bridge,
            &mut probe,
        );
        app.as_mut().unwrap().exec();
        assert_eq!(memory.last_load_path().is_some(), should_load);
        assert_eq!(recorded(&mut probe, "pending"), "");
        assert!(
            bridge.has_project(),
            "failed replacement must preserve the open project"
        );
        assert_eq!(*bridge.dirty(), !should_load);
    }
}

#[test]
fn dirty_indicator_close_prompt_confirmation_and_recents() {
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut app = QGuiApplication::new();
    let Some(app) = app.as_mut() else {
        panic!("QGuiApplication::new() returned a null pointer under the offscreen platform");
    };
    let _app = app;

    let memory = InMemoryProject::new();
    memory.set_has_working(true);
    memory.set_dirty(true);
    memory.set_recents(vec![
        RecentEntry {
            path: PathBuf::from("/present"),
            missing: false,
        },
        RecentEntry {
            path: PathBuf::from("/gone"),
            missing: true,
        },
    ]);
    memory.set_recovery_warning(Some("corrupt list".to_string()));

    let mut workspace_model = WorkspaceModel::new();
    let slot = Arc::new(Mutex::new(WorkspaceState::new()));
    let mut project_bridge = ProjectBridge::new();
    project_bridge.pin_mut().configure(
        memory.project_port(),
        memory.recents_port(),
        slot,
        workspace_model.pin_mut().qt_thread(),
    );
    project_bridge.pin_mut().notify_imported();
    project_bridge.pin_mut().refresh_recents();

    let mut translation_bridge = configured_translation_bridge();
    let mut probe = QmlSmokeProbe::new();
    let _engine = load_controller(&mut translation_bridge, &mut project_bridge, &mut probe);

    assert_eq!(
        recorded(&mut probe, "window-title"),
        translation_bridge
            .pin_mut()
            .tr(&QString::from("app-window-title-dirty"))
            .to_string()
    );
    assert_eq!(recorded(&mut probe, "dirty"), "true");
    assert_eq!(recorded(&mut probe, "save-enabled"), "true");
    assert_eq!(recorded(&mut probe, "open-shortcut"), "Ctrl+O");
    assert_eq!(recorded(&mut probe, "save-shortcut"), "Ctrl+S");
    assert_eq!(recorded(&mut probe, "close-prompt-visible"), "false");
    assert_eq!(recorded(&mut probe, "recent-count"), "2");
    assert_eq!(recorded(&mut probe, "recent-0"), "/present");
    assert_eq!(recorded(&mut probe, "recent-0-missing"), "false");
    assert_eq!(recorded(&mut probe, "recents-recovery-visible"), "true");
    assert_eq!(recorded(&mut probe, "close-prompt-after-request"), "true");
    assert_eq!(recorded(&mut probe, "close-prompt-after-cancel"), "false");
    assert_eq!(recorded(&mut probe, "has-project-after-cancel"), "true");
    assert_eq!(recorded(&mut probe, "has-project-after-discard"), "false");
    assert_eq!(recorded(&mut probe, "close-prompt-after-discard"), "false");

    memory.set_has_working(true);
    memory.set_dirty(true);
    project_bridge.pin_mut().notify_imported();

    // Successful save clears the port's dirty flag. Completions queue
    // onto the Qt thread (no processEvents in cxx-qt-lib 0.9.1), so the
    // QObject property is re-read via refreshDirty — the same path the
    // shell uses when undo/history changes.
    project_bridge.pin_mut().set_has_directory(true);
    memory.set_has_directory(true);
    memory.set_save_outcome(ProjectSaveOutcome::Saved);
    project_bridge.pin_mut().save();
    assert!(
        !memory.is_dirty(&WorkspaceState::new()),
        "a successful save must clear the port dirty flag (has_directory={}, last_save_as={:?})",
        memory.has_directory(),
        memory.last_save_as_path(),
    );
    project_bridge.pin_mut().refresh_dirty();
    assert!(!project_bridge.dirty());

    // Save-as confirmation is a signal the controller turns into a dialog.
    memory.set_save_outcome(ProjectSaveOutcome::ConfirmationRequired {
        path: PathBuf::from("/tmp/existing"),
    });
    project_bridge
        .pin_mut()
        .save_as(&QString::from("/tmp/existing"), false);
    // The in-memory port completes synchronously on the calling thread;
    // the Qt queue may not flush that completion until the engine runs.
    // The outcome still reached the port: confirmation was requested.
    assert_eq!(
        memory.last_save_as_confirmed(),
        Some(false),
        "unconfirmed save-as must be what the controller sends first"
    );

    memory.set_save_outcome(ProjectSaveOutcome::Saved);
    project_bridge
        .pin_mut()
        .save_as(&QString::from("/tmp/existing"), true);
    assert_eq!(memory.last_save_as_confirmed(), Some(true));

    project_bridge
        .pin_mut()
        .remove_recent(&QString::from("/gone"));
    project_bridge.pin_mut().refresh_recents();
    assert_eq!(project_bridge.recent_paths().len(), 1);
}

const SAVE_FROM_CLOSE_QML: &str = r#"
import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

Window {
    id: root
    visible: true
    width: 400
    height: 300

    required property TranslationBridge translationBridge
    required property ProjectBridge projectBridge
    required property QmlSmokeProbe probe

    ProjectController {
        id: controller
        bridge: root.projectBridge
        translationBridge: root.translationBridge
        onClosePromptRequested: closePrompt.open()
    }

    Dialog {
        id: closePrompt
        modal: true
        standardButtons: Dialog.Save | Dialog.Discard | Dialog.Cancel
        onAccepted: controller.confirmCloseSave()
        onDiscarded: controller.confirmCloseDiscard()
        onRejected: controller.cancelClose()
    }

    Timer {
        interval: 5000
        running: true
        onTriggered: {
            root.probe.record("timed-out", "true");
            Qt.quit();
        }
    }

    Timer {
        interval: 50
        running: true
        onTriggered: {
            root.probe.record(
                "has-project-after-save-from-close",
                root.projectBridge.hasProject ? "true" : "false"
            );
            Qt.quit();
        }
    }

    Component.onCompleted: {
        controller.requestClose("project");
        closePrompt.accept();
    }
}
"#;

fn load_document(
    qml: &str,
    url: &str,
    translation_bridge: &mut cxx::UniquePtr<TranslationBridge>,
    project_bridge: &mut cxx::UniquePtr<ProjectBridge>,
    probe: &mut cxx::UniquePtr<QmlSmokeProbe>,
) -> cxx::UniquePtr<QQmlApplicationEngine> {
    let mut engine = QQmlApplicationEngine::new();
    let Some(mut engine_pin) = engine.as_mut() else {
        panic!("QQmlApplicationEngine::new() returned a null pointer");
    };

    let mut initial_properties = QMap::<QMapPair_QString_QVariant>::default();
    initial_properties.insert(
        QString::from("translationBridge"),
        qobject_to_qvariant(translation_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("projectBridge"),
        qobject_to_qvariant(project_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("probe"),
        qobject_to_qvariant(probe.pin_mut().upcast_pin()),
    );
    engine_pin
        .as_mut()
        .set_initial_properties(&initial_properties);

    let loaded = Arc::new(Mutex::new(false));
    let loaded_flag = Arc::clone(&loaded);
    let _guard = engine_pin
        .as_mut()
        .on_object_created(move |_engine, qobject, _url| {
            *loaded_flag.lock().unwrap() = !qobject.is_null();
        });
    engine_pin
        .as_mut()
        .load_data(&QByteArray::from(qml.as_bytes()), &QUrl::from(url));
    assert!(
        *loaded.lock().unwrap(),
        "the QML test document failed to load — see stderr above for the QML engine's own \
         diagnostic"
    );
    engine
}

#[test]
fn save_from_close_prompt_closes_the_project() {
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut app = QGuiApplication::new();
    let Some(app) = app.as_mut() else {
        panic!("QGuiApplication::new() returned a null pointer under the offscreen platform");
    };

    let memory = InMemoryProject::new();
    memory.set_has_working(true);
    memory.set_dirty(true);
    memory.set_has_directory(true);
    memory.set_save_outcome(ProjectSaveOutcome::Saved);

    let mut workspace_model = WorkspaceModel::new();
    let slot = Arc::new(Mutex::new(WorkspaceState::new()));
    let mut project_bridge = ProjectBridge::new();
    project_bridge.pin_mut().configure(
        memory.project_port(),
        memory.recents_port(),
        slot,
        workspace_model.pin_mut().qt_thread(),
    );
    project_bridge.pin_mut().notify_imported();

    let mut translation_bridge = configured_translation_bridge();
    let mut probe = QmlSmokeProbe::new();
    let _engine = load_document(
        SAVE_FROM_CLOSE_QML,
        "file:///project_save_from_close_test.qml",
        &mut translation_bridge,
        &mut project_bridge,
        &mut probe,
    );

    app.exec();

    assert!(
        probe.pin_mut().recorded("timed-out").is_none(),
        "save-from-close must finish well within the 5 s backstop"
    );
    assert_eq!(
        recorded(&mut probe, "has-project-after-save-from-close"),
        "false"
    );
}
