import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

// Project-menu controller (`specs/project-save-load/tasks.md` task 14):
// Actions plus the close / save-as / recent-open orchestration. Mirrors
// `UndoRedoController.qml`: a host mounts the `Action`s into its Project
// menu and gets Ctrl+O / Ctrl+S for free.
//
// Dialogs and folder pickers are *not* children of this object. An `Item`
// that owns `Dialog`/`FolderDialog` children fails to instantiate when
// the host `ApplicationWindow` is itself loaded through a `Loader` —
// which is how `crates/ui/tests/workspace_shell_qml.rs` and
// `workspace_recovery_warning_qml.rs` load `main.qml`. Those surfaces
// live as direct `ApplicationWindow` children in `main.qml` (the same
// shape as `ConnectionsDialog.qml`) and call back into the functions
// here. Folder pickers are `QtQuick.Dialogs.FolderDialog` (Qt 6.5+,
// native on Wayland) because a project is a directory, not a single
// file — there is no existing native-dialog helper in this crate to reuse.
Item {
    id: root

    required property ProjectBridge bridge
    required property TranslationBridge translationBridge
    property WorkspaceModel workspaceModel

    signal openFolderRequested
    signal saveAsFolderRequested
    signal closePromptRequested
    signal saveAsConfirmRequested(string path)
    signal errorRequested(string messageKey, string detail)
    signal missingRecentRequested(string path)
    signal recentsRecoveryRequested

    property string pendingClose: ""
    property string pendingSaveAsPath: ""
    property string pendingMissingPath: ""
    property string pendingOpenPath: ""

    readonly property Action openAction: Action {
        text: {
            root.translationBridge.revision;
            return root.translationBridge.tr("workspace-menu-project-open");
        }
        shortcut: "Ctrl+O"
        enabled: !root.bridge.busy
        onTriggered: root.requestClose("open")
    }

    readonly property Action saveAction: Action {
        text: {
            root.translationBridge.revision;
            return root.translationBridge.tr("workspace-menu-project-save");
        }
        shortcut: "Ctrl+S"
        enabled: root.bridge.hasProject && !root.bridge.busy
        onTriggered: root.captureThenSave()
    }

    readonly property Action saveAsAction: Action {
        text: {
            root.translationBridge.revision;
            return root.translationBridge.tr("workspace-menu-project-save-as");
        }
        enabled: root.bridge.hasProject && !root.bridge.busy
        onTriggered: root.saveAsFolderRequested()
    }

    readonly property Action closeAction: Action {
        text: {
            root.translationBridge.revision;
            return root.translationBridge.tr("workspace-menu-project-close");
        }
        enabled: root.bridge.hasProject && !root.bridge.busy
        onTriggered: root.requestClose("project")
    }

    readonly property Action quitAction: Action {
        text: {
            root.translationBridge.revision;
            return root.translationBridge.tr("workspace-menu-project-quit");
        }
        shortcut: "Ctrl+Q"
        onTriggered: root.requestClose("quit")
    }

    function folderPath(url) {
        var value = url.toString();
        if (value.startsWith("file://")) {
            return decodeURIComponent(value.substring(7));
        }
        return value;
    }

    function requestClose(kind) {
        if (root.bridge.hasProject && root.bridge.dirty) {
            root.pendingClose = kind;
            root.closePromptRequested();
            return;
        }
        root.finishClose(kind);
    }

    function finishClose(kind) {
        if (kind === "open") {
            root.openFolderRequested();
            return;
        }
        if (kind === "replace") {
            var path = root.pendingOpenPath;
            root.pendingOpenPath = "";
            root.bridge.load(path);
            return;
        }
        if (kind === "project") {
            root.bridge.closeProject();
            return;
        }
        if (kind === "quit" || kind === "window") {
            if (root.bridge.hasProject) {
                root.bridge.closeProject();
            }
            Qt.quit();
        }
    }

    function captureLayout() {
        if (root.workspaceModel) {
            root.workspaceModel.captureLayoutSnapshot();
        }
    }

    function captureThenSave() {
        root.captureLayout();
        root.bridge.save();
    }

    function confirmCloseSave() {
        root.captureThenSave();
    }

    function confirmCloseDiscard() {
        var kind = root.pendingClose;
        root.pendingClose = "";
        root.finishClose(kind);
    }

    function cancelClose() {
        root.pendingClose = "";
        root.pendingOpenPath = "";
    }

    function confirmSaveAs() {
        root.captureLayout();
        root.bridge.saveAs(root.pendingSaveAsPath, true);
    }

    function saveAsUnconfirmed(path) {
        root.captureLayout();
        root.bridge.saveAs(path, false);
    }

    function openRecent(path, missing) {
        if (root.bridge.busy)
            return;
        if (missing) {
            root.pendingMissingPath = path;
            root.missingRecentRequested(path);
            return;
        }
        root.pendingOpenPath = path;
        root.requestClose("replace");
    }

    function removePendingMissing() {
        root.bridge.removeRecent(root.pendingMissingPath);
    }

    Connections {
        target: root.bridge

        function onSaveAsRequired() {
            root.saveAsFolderRequested();
        }

        function onConfirmationRequired(path) {
            root.pendingSaveAsPath = path;
            root.saveAsConfirmRequested(path);
        }

        function onSaveFailed(messageKey, detail) {
            root.cancelClose();
            root.errorRequested(messageKey, detail);
        }

        function onLoadFailed(messageKey, detail) {
            root.errorRequested(messageKey, detail);
        }

        function onSaveSucceeded() {
            if (root.pendingClose !== "") {
                var kind = root.pendingClose;
                root.pendingClose = "";
                root.finishClose(kind);
            }
        }
    }
}
