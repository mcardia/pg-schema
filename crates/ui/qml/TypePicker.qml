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
    property int columnIndex: -1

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
        onActivated: root.writeToSession()
        onAccepted: root.writeToSession()

        Component.onCompleted: root.syncFromSession()

        Connections {
            function onDataTypeChanged() {
                root.syncFromSession();
            }
            function onDataTypesChanged() {
                root.syncFromSession();
            }
            function onColumnsRevisionChanged() {
                root.syncFromSession();
            }

            target: root.session
        }
    }

    function currentType() {
        if (root.columnIndex >= 0)
            return root.session.columnDataType(root.columnIndex);
        return root.session.dataType;
    }

    function writeToSession() {
        const value = typeCombo.editText.length > 0 ? typeCombo.editText : typeCombo.currentText;
        if (root.columnIndex >= 0)
            root.session.setColumnDataType(root.columnIndex, value);
        else
            root.session.dataType = value;
    }

    function syncFromSession() {
        const index = typeCombo.find(root.currentType());
        if (index >= 0)
            typeCombo.currentIndex = index;
        else
            typeCombo.editText = root.currentType();
    }
}
