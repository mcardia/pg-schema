import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

// Yes/No prompt for save-as confirmation and missing-recent removal.
// Separate from `ProjectMessageDialog` because a binding on
// `standardButtons` fails to instantiate when `main.qml` is loaded
// through a `Loader`.
Dialog {
    id: root

    required property TranslationBridge translationBridge

    property string titleKey
    property string messageKey

    modal: true
    standardButtons: Dialog.Yes | Dialog.No
    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr(root.titleKey);
    }

    Label {
        wrapMode: Text.WordWrap
        text: {
            root.translationBridge.revision;
            root.messageKey;
            return root.translationBridge.tr(root.messageKey);
        }
    }
}
