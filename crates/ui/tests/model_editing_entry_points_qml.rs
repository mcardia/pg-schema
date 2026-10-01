//! Entity-tree / diagram create-flow QML smoke
//! (`specs/model-editing/tasks.md` task 22). Drives the real, shipped
//! `crates/ui/qml/SchemaWorkspace.qml` (and through it `EntityEditorHost.qml`)
//! against a real `EditSessionBridge` and `WorkspaceModel`. Proves:
//!
//! - `openCreate("table", …)` opens `TableEditor` pre-filled with the
//!   default name `"table"` (`load_create_table` on the bridge).
//! - Cancel (`Dialog.reject`) does not call confirm.
//! - Confirm inserts the entity into the session.
//! - `openDelete` opens the existing `DeleteImpactDialog`.
//! - A confirm the commit gate refuses with a diagnostic that names no field
//!   shows its banner text in the editor that is open.
//!
//! Tree/tab/diagram refresh after the commit is task 23 — this file does
//! not assert those surfaces. FR-003 placement is unit-tested on
//! `snapshot_after_model_edit` / `changed_diagram_node_ids`.
//!
//! ## Why `app.exec()` + `Qt.quit()`, not a manual event-pump
//!
//! Same reasoning as `crates/ui/tests/workspace_model_qml.rs`: `cxx-qt-lib`
//! 0.9.1 exposes no `QCoreApplication::processEvents` equivalent. A real
//! `Timer` gives `Loader` time to instantiate `EntityEditorHost` before
//! the wrapper calls `openCreate`.

use std::sync::{Arc, Mutex};

use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString,
    QUrl,
};

use pg_schema_core::editing::EditOperationService;
use pg_schema_core::model::{EntityId, ObjectName, RowSecurity, SchemaModel, Table};
use ui::edit_session_bridge::qobject::EditSessionBridge;
use ui::i18n::bridge_state::LanguageOverridePersister;
use ui::i18n::catalog::{CatalogRegistry, shipped_catalogs};
use ui::i18n::resolver::Resolver;
use ui::i18n::selector::LanguageOverride;
use ui::i18n_bridge::qobject::TranslationBridge;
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

fn id(value: &str) -> EntityId {
    EntityId::new(value).unwrap()
}

fn name(value: &str) -> ObjectName {
    ObjectName::new(value).unwrap()
}

fn table(value: &str) -> Table {
    table_with_id(&format!("tbl_{value}"), value)
}

fn table_with_id(table_id: &str, value: &str) -> Table {
    Table::new(
        id(table_id),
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
    required property EditSessionBridge editSession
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
        editSession: root.editSession
    }

    Timer {
        id: afterLoadTimer
        interval: 80
        running: false
        repeat: false
        onTriggered: {
            root.probe.record("host-ready", workspace.editorHost ? "true" : "false");
            root.probe.record("menu-ready", workspace.treeContextMenu ? "true" : "false");

            workspace.openCreate("table", "hr", "");
            const host = workspace.editorHost;
            root.probe.record("create-visible", host && host.tableEditor.visible ? "true" : "false");
            root.probe.record("create-name", root.editSession.name);
            root.probe.record("create-confirm-before-cancel", root.editSession.confirmSucceeded ? "true" : "false");

            host.tableEditor.reject();
            root.probe.record("after-cancel-visible", host.tableEditor.visible ? "true" : "false");
            root.probe.record("after-cancel-confirm", root.editSession.confirmSucceeded ? "true" : "false");
            root.probe.record("after-cancel-exists", root.editSession.loadTable("hr", "table") ? "true" : "false");

            workspace.openCreate("table", "hr", "");
            const confirmed = root.editSession.confirm();
            root.probe.record("after-confirm-ok", confirmed ? "true" : "false");
            root.probe.record("after-confirm-flag", root.editSession.confirmSucceeded ? "true" : "false");
            root.probe.record("after-confirm-exists", root.editSession.loadTable("hr", "table") ? "true" : "false");

            workspace.openDelete("table", "hr", "employees", "");
            root.probe.record("delete-visible", host.deleteImpactDialog.visible ? "true" : "false");
            Qt.quit();
        }
    }

    Component.onCompleted: afterLoadTimer.running = true
}
"#;

fn recorded(probe: &mut cxx::UniquePtr<QmlSmokeProbe>, key: &str) -> String {
    probe
        .pin_mut()
        .recorded(key)
        .unwrap_or_else(|| panic!("probe never recorded a value for {key:?}"))
}

/// Runs `wrapper_qml` against the given bridges under the offscreen platform
/// and returns the probe it recorded into. Every `#[test]` of this file runs
/// alone in its own process under `cargo-nextest` (TESTING.md's runner; a
/// single filtered `cargo test` is the other valid form), so each creates the
/// one `QGuiApplication` its process may hold.
fn run_wrapper(
    wrapper_qml: &str,
    workspace_model: &mut cxx::UniquePtr<WorkspaceModel>,
    edit_session: &mut cxx::UniquePtr<EditSessionBridge>,
) -> cxx::UniquePtr<QmlSmokeProbe> {
    // SAFETY: see the function documentation: one process per test.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut translation_bridge = configured_translation_bridge();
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
        QString::from("editSession"),
        qobject_to_qvariant(edit_session.pin_mut().upcast_pin()),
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
        &QByteArray::from(wrapper_qml.as_bytes()),
        &QUrl::from("file:///model_editing_entry_points_wrapper.qml"),
    );
    assert!(
        *loaded.lock().unwrap(),
        "the wrapper QML test document failed to load — see stderr above for the QML engine's \
         own diagnostic"
    );

    app.exec();

    assert!(
        probe.pin_mut().recorded("timed-out").is_none(),
        "the scripted sequence must finish well within the 5 s backstop"
    );
    probe
}

#[test]
fn create_flow_opens_the_table_editor_cancel_skips_confirm_and_delete_opens_impact() {
    let schema = hr_schema();
    let mut workspace_model = WorkspaceModel::new();
    workspace_model.pin_mut().set_model(vec![schema.clone()]);

    let mut edit_session = EditSessionBridge::new();
    edit_session
        .pin_mut()
        .bind_service(EditOperationService::new(vec![schema], Vec::new()));

    let mut probe = run_wrapper(WRAPPER_QML, &mut workspace_model, &mut edit_session);

    assert_eq!(recorded(&mut probe, "host-ready"), "true");
    assert_eq!(recorded(&mut probe, "menu-ready"), "true");
    assert_eq!(recorded(&mut probe, "create-visible"), "true");
    assert_eq!(recorded(&mut probe, "create-name"), "table");
    assert_eq!(
        recorded(&mut probe, "create-confirm-before-cancel"),
        "false"
    );
    assert_eq!(recorded(&mut probe, "after-cancel-visible"), "false");
    assert_eq!(recorded(&mut probe, "after-cancel-confirm"), "false");
    assert_eq!(recorded(&mut probe, "after-cancel-exists"), "false");
    assert_eq!(recorded(&mut probe, "after-confirm-ok"), "true");
    assert_eq!(recorded(&mut probe, "after-confirm-flag"), "true");
    assert_eq!(recorded(&mut probe, "after-confirm-exists"), "true");
    assert_eq!(recorded(&mut probe, "delete-visible"), "true");
}

/// The commit gate refuses a create whose draft id the model came to hold,
/// with a diagnostic that names no field; the editor the draft opened in must
/// show that cause in its banner, not leave Confirm silent.
const REFUSED_CONFIRM_WRAPPER_QML: &str = r#"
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
    required property EditSessionBridge editSession
    required property QmlSmokeProbe probe

    Timer {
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
        editSession: root.editSession
    }

    // Every visible item under `item` that carries a text, in tree order.
    function visibleTexts(item, out) {
        if (item === null || item === undefined)
            return out;
        if (item.visible === true && typeof item.text === "string" && item.text.length > 0)
            out.push(item.text);
        const children = item.children;
        for (let index = 0; children !== undefined && index < children.length; ++index)
            visibleTexts(children[index], out);
        if (item.contentItem !== undefined && item.contentItem !== null && item.contentItem !== item)
            visibleTexts(item.contentItem, out);
        return out;
    }

    Timer {
        id: afterLoadTimer
        interval: 80
        running: false
        repeat: false
        onTriggered: {
            const host = workspace.editorHost;
            host.tableEditor.open();
            root.probe.record("editor-visible", host.tableEditor.visible ? "true" : "false");

            const confirmed = root.editSession.confirm();
            root.probe.record("confirm-ok", confirmed ? "true" : "false");
            root.probe.record("apply-error-key", root.editSession.applyErrorKey);
            root.probe.record("expected-text", root.translationBridge.tr(root.editSession.applyErrorKey));
            root.probe.record("banner-texts", root.visibleTexts(host.tableEditor.contentItem, []).join("\n"));
            Qt.quit();
        }
    }

    Component.onCompleted: afterLoadTimer.running = true
}
"#;

#[test]
fn a_refused_create_shows_its_banner_text_in_the_open_editor() {
    let schema = hr_schema();
    let mut workspace_model = WorkspaceModel::new();
    workspace_model.pin_mut().set_model(vec![schema.clone()]);

    // The draft is minted as `tbl_draft_1`; the model then comes to hold a
    // table with that id (as a model replaced under an open draft would).
    let mut edit_session = EditSessionBridge::new();
    edit_session
        .pin_mut()
        .bind_service(EditOperationService::new(vec![schema], Vec::new()));
    assert!(
        edit_session
            .pin_mut()
            .load_create_table(&QString::from("hr"))
    );
    let holder = table_with_id("tbl_draft_1", "other");
    edit_session.pin_mut().apply_live_model(
        vec![SchemaModel::new(
            id("sch_hr"),
            name("hr"),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![holder],
            vec![],
            vec![],
            vec![],
            vec![],
        )],
        Vec::new(),
    );

    let mut probe = run_wrapper(
        REFUSED_CONFIRM_WRAPPER_QML,
        &mut workspace_model,
        &mut edit_session,
    );

    assert_eq!(recorded(&mut probe, "editor-visible"), "true");
    assert_eq!(recorded(&mut probe, "confirm-ok"), "false");
    let key = recorded(&mut probe, "apply-error-key");
    assert_eq!(key, "error-edit-duplicate-id-elsewhere");
    let expected = recorded(&mut probe, "expected-text");
    assert!(
        !expected.is_empty() && expected != key,
        "the key resolves to catalog text, not to itself: {expected:?}"
    );
    let banner_texts = recorded(&mut probe, "banner-texts");
    assert!(
        banner_texts.lines().any(|text| text == expected),
        "the editor shows the banner text {expected:?}; its visible texts are {banner_texts:?}"
    );
}
