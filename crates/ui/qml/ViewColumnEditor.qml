import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// One view / materialized-view output column (specs/model-editing/tasks.md
// task 20). Name, data type, and comment only — view columns have no
// table-column generation fields.
ColumnLayout {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session
    required property int columnIndex

    readonly property string namePath: "columns[" + root.columnIndex + "].name"
    readonly property string dataTypePath: "columns[" + root.columnIndex + "].dataType"

    spacing: 8

    function tr(key, args) {
        root.translationBridge.revision;
        return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
    }

    IdentifierField {
        Layout.fillWidth: true
        translationBridge: root.translationBridge
        session: root.session
        columnIndex: root.columnIndex
        fieldPath: root.namePath
    }

    TypePicker {
        Layout.fillWidth: true
        translationBridge: root.translationBridge
        session: root.session
        columnIndex: root.columnIndex
    }

    Label {
        id: dataTypeDiagnostic

        Layout.fillWidth: true
        visible: dataTypeDiagnostic.text.length > 0
        wrapMode: Text.WordWrap
        text: {
            root.session.diagnosticsRevision;
            root.translationBridge.revision;
            const key = root.session.diagnosticKey(root.dataTypePath);
            if (key.length === 0)
                return "";
            return root.tr(key, root.session.diagnosticArgs(root.dataTypePath));
        }
    }

    Label {
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-comment-label");
        }
    }

    TextField {
        id: commentField

        Layout.fillWidth: true
        text: {
            root.session.columnsRevision;
            return root.session.columnComment(root.columnIndex);
        }
        onTextEdited: root.session.setColumnComment(root.columnIndex, commentField.text)
    }
}
