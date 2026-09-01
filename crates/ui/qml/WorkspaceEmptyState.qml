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
// with no "if landed" qualifier. "Manage connections", "Import a
// database", and "Open a project" are all wired
// (`manageConnectionsRequested` / `importRequested` /
// `openProjectRequested`). Recent projects, when present, emit
// `openRecentRequested`.
//
// The three actions are exposed as root-level `readonly property Action`
// values — mirroring `UndoRedoController.qml`'s own `undoAction`/
// `redoAction` shape exactly, not a QML idiom invented for this file —
// so a host can observe or (for `manageConnectionsAction`) trigger them
// the same documented way.
Pane {
    id: root

    required property TranslationBridge translationBridge
    property ProjectBridge projectBridge

    signal manageConnectionsRequested
    signal importRequested
    signal openProjectRequested
    signal openRecentRequested(string path, bool missing)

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
        text: {
            root.translationBridge.revision;
            return root.translationBridge.tr("workspace-empty-state-open-project-button");
        }
        onTriggered: root.openProjectRequested()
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

        Label {
            visible: root.projectBridge && root.projectBridge.recentCount > 0
            Layout.alignment: Qt.AlignHCenter
            text: {
                root.translationBridge.revision;
                return root.translationBridge.tr("workspace-empty-state-recent-heading");
            }
        }

        ListView {
            id: recentList

            visible: root.projectBridge && root.projectBridge.recentCount > 0
            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: 480
            Layout.preferredHeight: Math.min(contentHeight, 160)
            clip: true
            model: root.projectBridge ? root.projectBridge.recentCount : 0
            delegate: ItemDelegate {
                required property int index
                width: recentList.width
                text: {
                    root.translationBridge.revision;
                    var path = root.projectBridge.recentPaths[index];
                    var missing = root.projectBridge.recentMissing[index] === "true";
                    if (missing) {
                        return path + " — " + root.translationBridge.tr("workspace-empty-state-recent-missing");
                    }
                    return path;
                }
                onClicked: {
                    var path = root.projectBridge.recentPaths[index];
                    var missing = root.projectBridge.recentMissing[index] === "true";
                    root.openRecentRequested(path, missing);
                }
            }
        }
    }
}
