pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Table structured editor (specs/model-editing/tasks.md task 18). Owns
// table-level name, comment, unlogged, and the columns list. Constraints,
// indexes, triggers, RLS, and partition fields are later tasks.
// Confirm is the only validation/apply decision; cancel does not call it.
Dialog {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session

    modal: true
    standardButtons: Dialog.NoButton
    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr("edit-table-editor-title");
    }

    function tr(key, args) {
        root.translationBridge.revision;
        return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
    }

    readonly property var columnIndices: {
        const n = root.session.columnCount;
        const out = [];
        for (let i = 0; i < n; i++)
            out.push(i);
        return out;
    }

    contentItem: ColumnLayout {
        spacing: 8

        IdentifierField {
            Layout.fillWidth: true
            translationBridge: root.translationBridge
            session: root.session
            fieldPath: "name"
        }

        Label {
            text: {
                root.translationBridge.revision;
                return root.tr("edit-field-comment-label");
            }
        }

        TextField {
            id: tableCommentField

            Layout.fillWidth: true
            text: root.session.comment
            onTextEdited: root.session.comment = tableCommentField.text
        }

        CheckBox {
            id: unloggedBox

            checked: root.session.unlogged
            text: {
                root.translationBridge.revision;
                return root.tr("edit-field-unlogged-label");
            }
            onToggled: root.session.unlogged = unloggedBox.checked
        }

        Label {
            text: {
                root.translationBridge.revision;
                return root.tr("edit-table-columns-heading");
            }
        }

        ListView {
            id: columnsView

            Layout.fillWidth: true
            Layout.preferredHeight: 280
            clip: true
            model: root.columnIndices
            spacing: 12
            delegate: ColumnEditor {
                required property var modelData
                width: columnsView.width
                translationBridge: root.translationBridge
                session: root.session
                columnIndex: modelData
            }
        }

        RowLayout {
            Button {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-table-add-column");
                }
                onClicked: root.session.addColumn()
            }

            Button {
                enabled: root.session.columnCount > 0
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-table-remove-column");
                }
                onClicked: root.session.removeColumn(root.session.columnCount - 1)
            }
        }

        Label {
            id: applyErrorLabel

            Layout.fillWidth: true
            visible: applyErrorLabel.text.length > 0
            wrapMode: Text.WordWrap
            text: {
                root.session.diagnosticsRevision;
                root.translationBridge.revision;
                const key = root.session.applyErrorKey;
                if (key.length === 0)
                    return "";
                return root.tr(key);
            }
        }
    }

    footer: DialogButtonBox {
        Button {
            text: {
                root.translationBridge.revision;
                return root.tr("edit-editor-confirm");
            }
            enabled: !root.session.editingLocked
            DialogButtonBox.buttonRole: DialogButtonBox.AcceptRole
            onClicked: {
                if (root.session.confirm())
                    root.accept();
            }
        }

        Button {
            text: {
                root.translationBridge.revision;
                return root.tr("edit-editor-cancel");
            }
            DialogButtonBox.buttonRole: DialogButtonBox.RejectRole
            onClicked: root.reject()
        }
    }
}
