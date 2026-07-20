import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

// A minimal prompt for the new name a "Duplicate" action needs (spec: create,
// edit, duplicate, and delete named connection definitions). Collects the
// name only — `ConnectionEditorForm.qml` performs the actual
// `definitionsModel.duplicate(...)` call and reads `newName` once `accepted`
// fires, so a duplicate-name rejection surfaces through the same
// `lastError`-backed label the rest of the form already uses.
Dialog {
    id: root

    required property TranslationBridge translationBridge

    property alias newName: nameField.text

    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr("connection-duplicate-dialog-title");
    }
    modal: true
    standardButtons: Dialog.Ok | Dialog.Cancel

    onOpened: {
        nameField.text = "";
        nameField.forceActiveFocus();
    }

    contentItem: TextField {
        id: nameField

        placeholderText: {
            root.translationBridge.revision;
            return root.translationBridge.tr("connection-duplicate-dialog-placeholder");
        }
    }
}
