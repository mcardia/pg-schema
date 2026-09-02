pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Enum structured editor (specs/model-editing/tasks.md task 21).
// Confirm is the only validate/apply decision; cancel does not call it.
Dialog {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session

    modal: true
    standardButtons: Dialog.NoButton
    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr("edit-enum-editor-title");
    }

    readonly property var valueIndices: {
        const n = root.session.enumValueCount;
        const out = [];
        for (let i = 0; i < n; i++)
            out.push(i);
        return out;
    }

    function tr(key, args) {
        root.translationBridge.revision;
        return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
    }

    contentItem: ScrollView {
        clip: true
        implicitWidth: 480
        implicitHeight: 360

        ColumnLayout {
            spacing: 8
            width: 456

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
                id: commentField

                Layout.fillWidth: true
                text: root.session.comment
                onTextEdited: root.session.comment = commentField.text
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-enum-values-heading");
                }
            }

            ListView {
                id: valuesView

                Layout.fillWidth: true
                Layout.preferredHeight: 160
                clip: true
                model: root.valueIndices
                spacing: 8
                delegate: ColumnLayout {
                    required property var modelData
                    width: valuesView.width
                    spacing: 2

                    Label {
                        text: {
                            root.translationBridge.revision;
                            return root.tr("edit-field-enum-value-label");
                        }
                    }

                    TextField {
                        id: valueField

                        Layout.fillWidth: true
                        text: {
                            root.session.columnsRevision;
                            return root.session.enumValue(modelData);
                        }
                        onTextEdited: root.session.setEnumValue(modelData, valueField.text)
                    }
                }
            }

            RowLayout {
                Button {
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-enum-add-value");
                    }
                    onClicked: root.session.addEnumValue()
                }

                Button {
                    enabled: root.session.enumValueCount > 0
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-enum-remove-value");
                    }
                    onClicked: root.session.removeEnumValue(root.session.enumValueCount - 1)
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
