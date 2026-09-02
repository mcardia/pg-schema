pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Partition structured editor (specs/model-editing/tasks.md task 21).
// A partition is a Table with partition fields set. Confirm is the only
// validate/apply decision; cancel does not call it.
Dialog {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session

    modal: true
    standardButtons: Dialog.NoButton
    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr("edit-partition-editor-title");
    }

    readonly property var columnIndices: {
        const n = root.session.columnCount;
        const out = [];
        for (let i = 0; i < n; i++)
            out.push(i);
        return out;
    }
    readonly property var keyIndices: {
        const n = root.session.partitionKeyCount;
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
                Layout.preferredHeight: 180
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
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-partition-of-label");
                }
            }

            TextField {
                id: partitionOfField

                Layout.fillWidth: true
                text: root.session.partitionOf
                onTextEdited: root.session.partitionOf = partitionOfField.text
            }

            Label {
                id: partitionOfDiagnostic

                Layout.fillWidth: true
                visible: partitionOfDiagnostic.text.length > 0
                wrapMode: Text.WordWrap
                text: root.diagnosticText("partitionOf")
            }

            CheckBox {
                id: partitionOfExternalBox

                checked: root.session.partitionOfExternal
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-partition-of-external-label");
                }
                onToggled: root.session.partitionOfExternal = partitionOfExternalBox.checked
            }

            CheckBox {
                id: defaultPartitionBox

                checked: root.session.isDefaultPartition
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-default-partition-label");
                }
                onToggled: root.session.applyIsDefaultPartition(defaultPartitionBox.checked)
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-partition-bound-label");
                }
            }

            TextField {
                id: boundField

                Layout.fillWidth: true
                text: root.session.partitionBound
                onTextEdited: root.session.partitionBound = boundField.text
            }

            Label {
                id: partitionBoundDiagnostic

                Layout.fillWidth: true
                visible: partitionBoundDiagnostic.text.length > 0
                wrapMode: Text.WordWrap
                text: root.diagnosticText("partitionBound")
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-partition-strategy-label");
                }
            }

            ComboBox {
                id: strategyCombo

                Layout.fillWidth: true
                textRole: "label"
                valueRole: "value"
                model: {
                    root.translationBridge.revision;
                    return [
                        {
                            "value": "",
                            "label": root.tr("edit-partition-strategy-none")
                        },
                        {
                            "value": "range",
                            "label": root.tr("edit-partition-strategy-range")
                        },
                        {
                            "value": "list",
                            "label": root.tr("edit-partition-strategy-list")
                        },
                        {
                            "value": "hash",
                            "label": root.tr("edit-partition-strategy-hash")
                        }
                    ];
                }
                onActivated: root.session.applyPartitionStrategy(strategyCombo.currentValue)

                Component.onCompleted: strategyCombo.currentIndex = strategyCombo.indexOfValue(root.session.partitionStrategy)

                Connections {
                    function onPartitionStrategyChanged() {
                        strategyCombo.currentIndex = strategyCombo.indexOfValue(root.session.partitionStrategy);
                    }

                    target: root.session
                }
            }

            Label {
                visible: root.session.partitionStrategy.length > 0
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-partition-keys-heading");
                }
            }

            ListView {
                id: keysView

                Layout.fillWidth: true
                Layout.preferredHeight: 80
                clip: true
                visible: root.session.partitionStrategy.length > 0
                model: root.keyIndices
                spacing: 8
                delegate: ColumnLayout {
                    required property var modelData
                    width: keysView.width
                    spacing: 2

                    Label {
                        text: {
                            root.translationBridge.revision;
                            return root.tr("edit-field-partition-key-label");
                        }
                    }

                    TextField {
                        id: keyField

                        Layout.fillWidth: true
                        text: {
                            root.session.columnsRevision;
                            return root.session.partitionKey(modelData);
                        }
                        onTextEdited: root.session.setPartitionKey(modelData, keyField.text)
                    }
                }
            }

            RowLayout {
                visible: root.session.partitionStrategy.length > 0

                Button {
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-partition-add-key");
                    }
                    onClicked: root.session.addPartitionKey()
                }

                Button {
                    enabled: root.session.partitionKeyCount > 0
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-partition-remove-key");
                    }
                    onClicked: root.session.removePartitionKey(root.session.partitionKeyCount - 1)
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
