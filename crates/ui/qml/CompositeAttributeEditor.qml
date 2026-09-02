pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// One composite-type attribute (specs/model-editing/tasks.md task 21).
// Nested FieldPaths are `attributes[N].…`.
ColumnLayout {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session
    required property int attributeIndex

    readonly property string namePath: "attributes[" + root.attributeIndex + "].name"
    readonly property string dataTypePath: "attributes[" + root.attributeIndex + "].dataType"

    spacing: 8

    function tr(key, args) {
        root.translationBridge.revision;
        return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
    }

    IdentifierField {
        Layout.fillWidth: true
        translationBridge: root.translationBridge
        session: root.session
        columnIndex: root.attributeIndex
        fieldPath: root.namePath
    }

    TypePicker {
        Layout.fillWidth: true
        translationBridge: root.translationBridge
        session: root.session
        columnIndex: root.attributeIndex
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
            return root.tr("edit-field-collation-label");
        }
    }

    TextField {
        id: collationField

        Layout.fillWidth: true
        text: {
            root.session.columnsRevision;
            return root.session.columnCollation(root.attributeIndex);
        }
        onTextEdited: root.session.setColumnCollation(root.attributeIndex, collationField.text)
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
            return root.session.columnComment(root.attributeIndex);
        }
        onTextEdited: root.session.setColumnComment(root.attributeIndex, commentField.text)
    }
}
