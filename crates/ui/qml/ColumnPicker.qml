import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Shared column picker (specs/model-editing/tasks.md task 17). The
// column list is the parent table's columns as exposed by the
// edit-session bridge — QML does not walk the model itself.
ColumnLayout {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session

    spacing: 2

    Label {
        text: {
            root.translationBridge.revision;
            return root.translationBridge.tr("edit-field-column-label");
        }
    }

    ComboBox {
        id: columnCombo

        Layout.fillWidth: true
        model: root.session.columnNames
        onActivated: root.session.selectedColumn = columnCombo.currentText

        Component.onCompleted: root.syncFromSession()

        Connections {
            function onSelectedColumnChanged() {
                root.syncFromSession();
            }
            function onColumnNamesChanged() {
                root.syncFromSession();
            }

            target: root.session
        }
    }

    function syncFromSession() {
        const index = columnCombo.find(root.session.selectedColumn);
        if (index >= 0)
            columnCombo.currentIndex = index;
    }
}
