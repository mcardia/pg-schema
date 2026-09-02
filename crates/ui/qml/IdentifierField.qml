import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Shared identifier editor (specs/model-editing/tasks.md task 17). QML is
// view-only (docs/standards/QT-QML.md): the text is a two-way bind to
// `session.name`; validation diagnostics come from the edit-session
// bridge after confirm, keyed by `fieldPath` (a C4 FieldPath string).
ColumnLayout {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session
    property string fieldPath: "name"
    property int columnIndex: -1

    spacing: 2

    function tr(key, args) {
        root.translationBridge.revision;
        return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
    }

    Label {
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-name-label");
        }
    }

    TextField {
        id: nameField

        Layout.fillWidth: true
        text: {
            root.session.columnsRevision;
            if (root.columnIndex >= 0)
                return root.session.columnName(root.columnIndex);
            return root.session.name;
        }
        onTextEdited: {
            if (root.columnIndex >= 0)
                root.session.setColumnName(root.columnIndex, nameField.text);
            else
                root.session.name = nameField.text;
        }
    }

    Label {
        id: diagnosticLabel

        Layout.fillWidth: true
        visible: diagnosticLabel.text.length > 0
        wrapMode: Text.WordWrap
        text: {
            root.session.diagnosticsRevision;
            root.translationBridge.revision;
            const key = root.session.diagnosticKey(root.fieldPath);
            if (key.length === 0)
                return "";
            return root.tr(key, root.session.diagnosticArgs(root.fieldPath));
        }
    }
}
