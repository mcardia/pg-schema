pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Extension structured editor (specs/model-editing/tasks.md task 21).
// Database-scoped, not schema-scoped. Confirm is the only validate/apply
// decision; cancel does not call it.
Dialog {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session

    modal: true
    standardButtons: Dialog.NoButton
    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr("edit-extension-editor-title");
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
        implicitHeight: 320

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
                    return root.tr("edit-field-extension-version-label");
                }
            }

            TextField {
                id: versionField

                Layout.fillWidth: true
                text: root.session.extensionVersion
                onTextEdited: root.session.extensionVersion = versionField.text
            }

            Label {
                id: versionDiagnostic

                Layout.fillWidth: true
                visible: versionDiagnostic.text.length > 0
                wrapMode: Text.WordWrap
                text: root.diagnosticText("version")
            }

            CheckBox {
                id: relocatableBox

                checked: root.session.relocatable
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-relocatable-label");
                }
                onToggled: root.session.relocatable = relocatableBox.checked
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-install-schema-label");
                }
            }

            TextField {
                id: installSchemaField

                Layout.fillWidth: true
                text: root.session.installSchema
                onTextEdited: root.session.installSchema = installSchemaField.text
            }

            Label {
                id: installSchemaDiagnostic

                Layout.fillWidth: true
                visible: installSchemaDiagnostic.text.length > 0
                wrapMode: Text.WordWrap
                text: root.diagnosticText("installSchema")
            }

            CheckBox {
                id: installSchemaExternalBox

                checked: root.session.installSchemaExternal
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-install-schema-external-label");
                }
                onToggled: root.session.installSchemaExternal = installSchemaExternalBox.checked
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
