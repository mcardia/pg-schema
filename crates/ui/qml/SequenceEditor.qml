pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Sequence structured editor (specs/model-editing/tasks.md task 21).
// Confirm is the only validate/apply decision; cancel does not call it.
Dialog {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session

    modal: true
    standardButtons: Dialog.NoButton
    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr("edit-sequence-editor-title");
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
                id: dataTypeDiagnostic

                Layout.fillWidth: true
                visible: dataTypeDiagnostic.text.length > 0
                wrapMode: Text.WordWrap
                text: root.diagnosticText("dataType")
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
                    return root.tr("edit-field-identity-sequence-start-label");
                }
            }

            TextField {
                id: startField

                Layout.fillWidth: true
                text: root.session.seqStart
                onTextEdited: root.session.seqStart = startField.text
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-identity-sequence-increment-label");
                }
            }

            TextField {
                id: incrementField

                Layout.fillWidth: true
                text: root.session.seqIncrement
                onTextEdited: root.session.seqIncrement = incrementField.text
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-identity-sequence-min-label");
                }
            }

            TextField {
                id: minField

                Layout.fillWidth: true
                text: root.session.seqMin
                onTextEdited: root.session.seqMin = minField.text
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-identity-sequence-max-label");
                }
            }

            TextField {
                id: maxField

                Layout.fillWidth: true
                text: root.session.seqMax
                onTextEdited: root.session.seqMax = maxField.text
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-identity-sequence-cache-label");
                }
            }

            TextField {
                id: cacheField

                Layout.fillWidth: true
                text: root.session.seqCache
                onTextEdited: root.session.seqCache = cacheField.text
            }

            CheckBox {
                id: cycleBox

                checked: root.session.seqCycle
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-identity-sequence-cycle-label");
                }
                onToggled: root.session.seqCycle = cycleBox.checked
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-owned-by-label");
                }
            }

            TextField {
                id: ownedByField

                Layout.fillWidth: true
                text: root.session.ownedBy
                onTextEdited: root.session.ownedBy = ownedByField.text
            }

            Label {
                id: ownedByDiagnostic

                Layout.fillWidth: true
                visible: ownedByDiagnostic.text.length > 0
                wrapMode: Text.WordWrap
                text: root.diagnosticText("ownedBy")
            }

            CheckBox {
                id: ownedByExternalBox

                checked: root.session.ownedByExternal
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-owned-by-external-label");
                }
                onToggled: root.session.ownedByExternal = ownedByExternalBox.checked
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
