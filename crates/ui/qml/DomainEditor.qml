pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Domain structured editor (specs/model-editing/tasks.md task 21).
// Confirm is the only validate/apply decision; cancel does not call it.
Dialog {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session

    modal: true
    standardButtons: Dialog.NoButton
    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr("edit-domain-editor-title");
    }

    readonly property var checkIndices: {
        const n = root.session.domainCheckCount;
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

            TypePicker {
                Layout.fillWidth: true
                translationBridge: root.translationBridge
                session: root.session
                columnIndex: -1
            }

            Label {
                id: baseTypeDiagnostic

                Layout.fillWidth: true
                visible: baseTypeDiagnostic.text.length > 0
                wrapMode: Text.WordWrap
                text: root.diagnosticText("baseType")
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
                text: root.session.collation
                onTextEdited: root.session.collation = collationField.text
            }

            CheckBox {
                id: notNullBox

                checked: root.session.notNull
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-not-null-label");
                }
                onToggled: root.session.notNull = notNullBox.checked
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-default-expression-label");
                }
            }

            TextField {
                id: defaultField

                Layout.fillWidth: true
                text: root.session.defaultExpression
                onTextEdited: root.session.defaultExpression = defaultField.text
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-domain-checks-heading");
                }
            }

            ListView {
                id: checksView

                Layout.fillWidth: true
                Layout.preferredHeight: 180
                clip: true
                model: root.checkIndices
                spacing: 12
                delegate: DomainCheckEditor {
                    required property var modelData
                    width: checksView.width
                    translationBridge: root.translationBridge
                    session: root.session
                    checkIndex: modelData
                }
            }

            RowLayout {
                Button {
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-domain-add-check");
                    }
                    onClicked: root.session.addDomainCheck()
                }

                Button {
                    enabled: root.session.domainCheckCount > 0
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-domain-remove-check");
                    }
                    onClicked: root.session.removeDomainCheck(root.session.domainCheckCount - 1)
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
