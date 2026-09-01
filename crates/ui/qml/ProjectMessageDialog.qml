import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

// Shared OK / Yes-No prompt used for save-as confirmation, typed errors,
// missing recents, and a corrupt recents-list warning. Root `Dialog` so
// `main.qml` can mount it as an `ApplicationWindow` child (see
// `ProjectClosePrompt.qml`).
Dialog {
    id: root

    required property TranslationBridge translationBridge

    property string titleKey: "project-error-dialog-title"
    property string messageKey: "error-generic"
    property var messageArgs

    modal: true
    standardButtons: Dialog.Ok
    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr(root.titleKey);
    }

    Label {
        wrapMode: Text.WordWrap
        text: {
            root.translationBridge.revision;
            root.messageKey;
            root.messageArgs;
            if (root.messageArgs === undefined || root.messageArgs === null) {
                return root.translationBridge.tr(root.messageKey);
            }
            return root.translationBridge.trWithArgs(root.messageKey, root.messageArgs);
        }
    }
}
