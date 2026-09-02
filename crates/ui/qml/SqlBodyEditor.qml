import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Shared SQL/PL body editor (specs/model-editing/tasks.md task 17). The
// body is stored as-is and is not parsed — spec.md: bodies of views,
// functions, procedures, and trigger functions are unstructured text
// inside the structured editor. A blank body is rejected on confirm
// via the edit-session diagnostic keyed by `fieldPath`.
ColumnLayout {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session
    property string fieldPath: "definition"

    spacing: 2

    function tr(key, args) {
        root.translationBridge.revision;
        return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
    }

    Label {
        text: {
            root.translationBridge.revision;
            return root.translationBridge.tr("edit-field-sql-body-label");
        }
    }

    ScrollView {
        Layout.fillWidth: true
        Layout.fillHeight: true
        clip: true

        TextArea {
            id: bodyField

            wrapMode: TextArea.Wrap
            text: root.session.sqlBody
            onTextChanged: {
                if (bodyField.text !== root.session.sqlBody)
                    root.session.sqlBody = bodyField.text;
            }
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
