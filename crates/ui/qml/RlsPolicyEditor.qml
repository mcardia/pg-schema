pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// RLS-policy structured editor (specs/model-editing/tasks.md task 21).
// Table-scoped. Confirm is the only validate/apply decision; cancel does
// not call it.
Dialog {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session

    modal: true
    standardButtons: Dialog.NoButton
    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr("edit-rls-policy-editor-title");
    }

    readonly property var roleIndices: {
        const n = root.session.roleCount;
        const out = [];
        for (let i = 0; i < n; i++)
            out.push(i);
        return out;
    }

    function tr(key, args) {
        root.translationBridge.revision;
        return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
    }

    function diagnosticText(path) {
        root.session.diagnosticsRevision;
        root.translationBridge.revision;
        const key = root.session.diagnosticKey(path);
        if (key.length === 0)
            return "";
        return root.tr(key, root.session.diagnosticArgs(path));
    }

    contentItem: ScrollView {
        clip: true
        implicitWidth: 480
        implicitHeight: 420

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

            CheckBox {
                id: permissiveBox

                checked: root.session.permissive
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-permissive-label");
                }
                onToggled: root.session.permissive = permissiveBox.checked
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-policy-command-label");
                }
            }

            ComboBox {
                id: commandCombo

                Layout.fillWidth: true
                textRole: "label"
                valueRole: "value"
                model: {
                    root.translationBridge.revision;
                    return [
                        {
                            "value": "all",
                            "label": root.tr("edit-policy-command-all")
                        },
                        {
                            "value": "select",
                            "label": root.tr("edit-policy-command-select")
                        },
                        {
                            "value": "insert",
                            "label": root.tr("edit-policy-command-insert")
                        },
                        {
                            "value": "update",
                            "label": root.tr("edit-policy-command-update")
                        },
                        {
                            "value": "delete",
                            "label": root.tr("edit-policy-command-delete")
                        }
                    ];
                }
                onActivated: root.session.policyCommand = commandCombo.currentValue

                Component.onCompleted: commandCombo.currentIndex = commandCombo.indexOfValue(root.session.policyCommand)

                Connections {
                    function onPolicyCommandChanged() {
                        commandCombo.currentIndex = commandCombo.indexOfValue(root.session.policyCommand);
                    }

                    target: root.session
                }
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-rls-roles-heading");
                }
            }

            ListView {
                id: rolesView

                Layout.fillWidth: true
                Layout.preferredHeight: 100
                clip: true
                model: root.roleIndices
                spacing: 8
                delegate: ColumnLayout {
                    required property var modelData
                    width: rolesView.width
                    spacing: 2

                    Label {
                        text: {
                            root.translationBridge.revision;
                            return root.tr("edit-field-role-label");
                        }
                    }

                    TextField {
                        id: roleField

                        Layout.fillWidth: true
                        text: {
                            root.session.columnsRevision;
                            return root.session.role(modelData);
                        }
                        onTextEdited: root.session.setRole(modelData, roleField.text)
                    }

                    Label {
                        id: roleDiagnostic

                        Layout.fillWidth: true
                        visible: roleDiagnostic.text.length > 0
                        wrapMode: Text.WordWrap
                        text: root.diagnosticText("roles[" + modelData + "]")
                    }
                }
            }

            RowLayout {
                Button {
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-rls-add-role");
                    }
                    onClicked: root.session.addRole()
                }

                Button {
                    enabled: root.session.roleCount > 0
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-rls-remove-role");
                    }
                    onClicked: root.session.removeRole(root.session.roleCount - 1)
                }
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-using-expression-label");
                }
            }

            TextField {
                id: usingField

                Layout.fillWidth: true
                text: root.session.usingExpression
                onTextEdited: root.session.usingExpression = usingField.text
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-with-check-expression-label");
                }
            }

            TextField {
                id: withCheckField

                Layout.fillWidth: true
                text: root.session.withCheckExpression
                onTextEdited: root.session.withCheckExpression = withCheckField.text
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
