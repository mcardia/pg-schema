import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// The pre-import empty state (`specs/reverse-engineering/tasks.md` task 20,
// spec.md's "Workspace shell" FR): the main window's content until a model
// is loaded ("Given app start with no model loaded, then the main window
// shows the menu bar and a pre-import empty state offering the three entry
// actions: manage connections, import a database, open a project"). All
// three actions are rendered unconditionally — unlike the menu bar's own
// entries (`main.qml`'s own doc), this acceptance criterion names all three
// with no "if landed" qualifier. "Manage connections" and "Import a
// database" are both fully wired (`manageConnectionsRequested`/
// `importRequested`, specs/reverse-engineering/tasks.md task 21 adding the
// latter — mirroring the Database menu's own "Connections…"/"Import…"
// entries: each pair opens the same dialog instance, owned by whichever
// host mounts this component, per `main.qml`). "Open a project" has
// nothing to open yet — project open (specs/project-save-load/, not yet
// started) does not exist — so it stays present but disabled, the same
// "enabled reflects real availability" idiom `UndoRedoController.qml`
// already established (`enabled: root.bridge.canUndo`) rather than a
// dead click.
//
// The three actions are exposed as root-level `readonly property Action`
// values — mirroring `UndoRedoController.qml`'s own `undoAction`/
// `redoAction` shape exactly, not a QML idiom invented for this file —
// so a host can observe or (for `manageConnectionsAction`) trigger them
// the same documented way.
Pane {
    id: root

    required property TranslationBridge translationBridge

    signal manageConnectionsRequested
    signal importRequested

    readonly property Action manageConnectionsAction: Action {
        text: {
            root.translationBridge.revision;
            return root.translationBridge.tr("workspace-empty-state-manage-connections-button");
        }
        onTriggered: root.manageConnectionsRequested()
    }

    readonly property Action importAction: Action {
        text: {
            root.translationBridge.revision;
            return root.translationBridge.tr("workspace-empty-state-import-button");
        }
        onTriggered: root.importRequested()
    }

    readonly property Action openProjectAction: Action {
        enabled: false
        text: {
            root.translationBridge.revision;
            return root.translationBridge.tr("workspace-empty-state-open-project-button");
        }
    }

    ColumnLayout {
        anchors.centerIn: parent
        spacing: 16

        Label {
            id: guidanceLabel

            Layout.alignment: Qt.AlignHCenter
            Layout.maximumWidth: 480
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
            text: {
                root.translationBridge.revision;
                return root.translationBridge.tr("workspace-empty-state-guidance");
            }
        }

        RowLayout {
            Layout.alignment: Qt.AlignHCenter
            spacing: 8

            Button {
                id: manageConnectionsButton

                action: root.manageConnectionsAction
            }

            Button {
                id: importButton

                action: root.importAction
            }

            Button {
                id: openProjectButton

                action: root.openProjectAction
            }
        }
    }
}
