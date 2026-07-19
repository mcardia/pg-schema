import QtQuick
import QtQuick.Controls

// A minimal prompt for the new name a "Duplicate" action needs (spec: create,
// edit, duplicate, and delete named connection definitions). Collects the
// name only — `ConnectionEditorForm.qml` performs the actual
// `definitionsModel.duplicate(...)` call and reads `newName` once `accepted`
// fires, so a duplicate-name rejection surfaces through the same
// `lastError`-backed label the rest of the form already uses.
Dialog {
    id: root

    property alias newName: nameField.text

    title: "Duplicate connection"
    modal: true
    standardButtons: Dialog.Ok | Dialog.Cancel

    onOpened: {
        nameField.text = "";
        nameField.forceActiveFocus();
    }

    contentItem: TextField {
        id: nameField

        placeholderText: "New connection name"
    }
}
