import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

// Save / Discard / Cancel close prompt (`specs/project-save-load/tasks.md`
// task 14). A root `Dialog` like `SettingsDialog.qml` / `ConnectionsDialog.qml`
// so it can be a direct `ApplicationWindow` child — inline `Dialog`s nested
// under an `Item` fail when `main.qml` is loaded through a `Loader`.
Dialog {
    id: root

    required property TranslationBridge translationBridge

    modal: true
    standardButtons: Dialog.Save | Dialog.Discard | Dialog.Cancel
    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr("project-close-prompt-title");
    }

    Label {
        wrapMode: Text.WordWrap
        text: {
            root.translationBridge.revision;
            return root.translationBridge.tr("project-close-prompt-message");
        }
    }
}
