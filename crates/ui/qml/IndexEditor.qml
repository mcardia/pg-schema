pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Index structured editor (specs/model-editing/tasks.md task 19).
// Confirm is the only validate/apply decision; cancel does not call it.
Dialog {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session

    modal: true
    standardButtons: Dialog.NoButton
    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr("edit-index-editor-title");
    }

    readonly property var columnIndices: {
        const n = root.session.indexColumnCount;
        const out = [];
        for (let i = 0; i < n; i++)
            out.push(i);
        return out;
    }
    readonly property var includeIndices: {
        const n = root.session.indexIncludeCount;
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

            CheckBox {
                id: uniqueBox

                checked: root.session.indexUnique
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-index-unique-label");
                }
                onToggled: root.session.indexUnique = uniqueBox.checked
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-method-label");
                }
            }

            TextField {
                id: methodField

                Layout.fillWidth: true
                text: root.session.accessMethod
                onTextEdited: root.session.accessMethod = methodField.text
            }

            Label {
                id: methodDiagnostic

                Layout.fillWidth: true
                visible: methodDiagnostic.text.length > 0
                wrapMode: Text.WordWrap
                text: {
                    root.session.diagnosticsRevision;
                    root.translationBridge.revision;
                    const key = root.session.diagnosticKey("method");
                    if (key.length === 0)
                        return "";
                    return root.tr(key, root.session.diagnosticArgs("method"));
                }
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-index-columns-heading");
                }
            }

            ListView {
                id: columnsView

                Layout.fillWidth: true
                Layout.preferredHeight: 280
                clip: true
                model: root.columnIndices
                spacing: 12
                delegate: IndexElementEditor {
                    required property var modelData
                    width: columnsView.width
                    translationBridge: root.translationBridge
                    session: root.session
                    elementIndex: modelData
                    showOperator: false
                }
            }

            RowLayout {
                Button {
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-index-add-column");
                    }
                    onClicked: root.session.addIndexColumn()
                }

                Button {
                    enabled: root.session.indexColumnCount > 0
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-index-remove-column");
                    }
                    onClicked: root.session.removeIndexColumn(root.session.indexColumnCount - 1)
                }
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-index-include-heading");
                }
            }

            ListView {
                id: includeView

                Layout.fillWidth: true
                Layout.preferredHeight: 80
                clip: true
                model: root.includeIndices
                spacing: 8
                delegate: ColumnPicker {
                    required property var modelData
                    width: includeView.width
                    translationBridge: root.translationBridge
                    session: root.session
                    itemIndex: modelData
                    role: "indexInclude"
                    fieldPath: "include[" + modelData + "]"
                }
            }

            RowLayout {
                Button {
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-index-add-include");
                    }
                    onClicked: root.session.addIndexInclude()
                }

                Button {
                    enabled: root.session.indexIncludeCount > 0
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-index-remove-include");
                    }
                    onClicked: root.session.removeIndexInclude(root.session.indexIncludeCount - 1)
                }
            }

            CheckBox {
                id: nullsNotDistinctBox

                checked: root.session.nullsNotDistinct
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-nulls-not-distinct-label");
                }
                onToggled: root.session.nullsNotDistinct = nullsNotDistinctBox.checked
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-predicate-label");
                }
            }

            TextField {
                id: predicateField

                Layout.fillWidth: true
                text: root.session.predicate
                onTextEdited: root.session.predicate = predicateField.text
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
