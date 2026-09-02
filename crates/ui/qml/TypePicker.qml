import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Shared data-type picker (specs/model-editing/tasks.md task 17). The
// type list is owned by the edit-session bridge (built-in PostgreSQL
// types plus types from the loaded model) — QML never invents it.
ColumnLayout {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session

    spacing: 2

    Label {
        text: {
            root.translationBridge.revision;
            return root.translationBridge.tr("edit-field-data-type-label");
        }
    }

    ComboBox {
        id: typeCombo

        Layout.fillWidth: true
        editable: true
        model: root.session.dataTypes
        onActivated: root.session.dataType = typeCombo.currentText
        onAccepted: root.session.dataType = typeCombo.editText

        Component.onCompleted: root.syncFromSession()

        Connections {
            function onDataTypeChanged() {
                root.syncFromSession();
            }
            function onDataTypesChanged() {
                root.syncFromSession();
            }

            target: root.session
        }
    }

    function syncFromSession() {
        const index = typeCombo.find(root.session.dataType);
        if (index >= 0)
            typeCombo.currentIndex = index;
        else
            typeCombo.editText = root.session.dataType;
    }
}
