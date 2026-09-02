pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Procedure structured editor (specs/model-editing/tasks.md task 20).
// Confirm is the only validate/apply decision; cancel does not call it.
Dialog {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session

    modal: true
    standardButtons: Dialog.NoButton
    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr("edit-procedure-editor-title");
    }

    readonly property var argumentIndices: {
        const n = root.session.argumentCount;
        const out = [];
        for (let i = 0; i < n; i++)
            out.push(i);
        return out;
    }
    readonly property var configIndices: {
        const n = root.session.configParameterCount;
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

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-language-label");
                }
            }

            TextField {
                id: languageField

                Layout.fillWidth: true
                text: root.session.language
                onTextEdited: root.session.language = languageField.text
            }

            Label {
                id: languageDiagnostic

                Layout.fillWidth: true
                visible: languageDiagnostic.text.length > 0
                wrapMode: Text.WordWrap
                text: root.diagnosticText("language")
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-routine-security-label");
                }
            }

            ComboBox {
                id: securityCombo

                Layout.fillWidth: true
                textRole: "label"
                valueRole: "value"
                model: {
                    root.translationBridge.revision;
                    return [
                        {
                            "value": "invoker",
                            "label": root.tr("edit-routine-security-invoker")
                        },
                        {
                            "value": "definer",
                            "label": root.tr("edit-routine-security-definer")
                        }
                    ];
                }
                onActivated: root.session.routineSecurity = securityCombo.currentValue

                Component.onCompleted: securityCombo.currentIndex = securityCombo.indexOfValue(root.session.routineSecurity)

                Connections {
                    function onRoutineSecurityChanged() {
                        securityCombo.currentIndex = securityCombo.indexOfValue(root.session.routineSecurity);
                    }

                    target: root.session
                }
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-function-arguments-heading");
                }
            }

            ListView {
                id: argumentsView

                Layout.fillWidth: true
                Layout.preferredHeight: 200
                clip: true
                model: root.argumentIndices
                spacing: 12
                delegate: ArgumentEditor {
                    required property var modelData
                    width: argumentsView.width
                    translationBridge: root.translationBridge
                    session: root.session
                    argumentIndex: modelData
                }
            }

            RowLayout {
                Button {
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-function-add-argument");
                    }
                    onClicked: root.session.addArgument()
                }

                Button {
                    enabled: root.session.argumentCount > 0
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-function-remove-argument");
                    }
                    onClicked: root.session.removeArgument(root.session.argumentCount - 1)
                }
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-function-config-heading");
                }
            }

            ListView {
                id: configView

                Layout.fillWidth: true
                Layout.preferredHeight: 80
                clip: true
                model: root.configIndices
                spacing: 8
                delegate: ColumnLayout {
                    required property var modelData
                    width: configView.width
                    spacing: 2

                    Label {
                        text: {
                            root.translationBridge.revision;
                            return root.tr("edit-field-config-parameter-label");
                        }
                    }

                    TextField {
                        id: configField

                        Layout.fillWidth: true
                        text: {
                            root.session.columnsRevision;
                            return root.session.configParameter(modelData);
                        }
                        onTextEdited: root.session.setConfigParameter(modelData, configField.text)
                    }

                    Label {
                        id: configDiagnostic

                        Layout.fillWidth: true
                        visible: configDiagnostic.text.length > 0
                        wrapMode: Text.WordWrap
                        text: root.diagnosticText("configParameters[" + modelData + "]")
                    }
                }
            }

            RowLayout {
                Button {
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-function-add-config");
                    }
                    onClicked: root.session.addConfigParameter()
                }

                Button {
                    enabled: root.session.configParameterCount > 0
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-function-remove-config");
                    }
                    onClicked: root.session.removeConfigParameter(root.session.configParameterCount - 1)
                }
            }

            SqlBodyEditor {
                Layout.fillWidth: true
                Layout.preferredHeight: 140
                translationBridge: root.translationBridge
                session: root.session
                fieldPath: "sourceCode"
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
