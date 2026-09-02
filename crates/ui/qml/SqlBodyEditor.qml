import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Shared SQL/PL body editor (specs/model-editing/tasks.md task 17). The
// body is stored as-is and is not parsed — spec.md: bodies of views,
// functions, procedures, and trigger functions are unstructured text
// inside the structured editor.
ColumnLayout {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session

    spacing: 2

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
}
