pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Trigger structured editor (specs/model-editing/tasks.md task 20).
// UPDATE OF is a kind-switch: toggling it calls applyUpdateOfEnabled so
// an empty list gets a parent-column default. Confirm is the only
// validate/apply decision; cancel does not call it.
Dialog {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session

    modal: true
    standardButtons: Dialog.NoButton
    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr("edit-trigger-editor-title");
    }

    readonly property var argumentIndices: {
        const n = root.session.triggerArgumentCount;
        const out = [];
        for (let i = 0; i < n; i++)
            out.push(i);
        return out;
    }
    readonly property var updateOfIndices: {
        const n = root.session.updateOfColumnCount;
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
                    return root.tr("edit-field-trigger-timing-label");
                }
            }

            ComboBox {
                id: timingCombo

                Layout.fillWidth: true
                textRole: "label"
                valueRole: "value"
                model: {
                    root.translationBridge.revision;
                    return [
                        {
                            "value": "before",
                            "label": root.tr("edit-trigger-timing-before")
                        },
                        {
                            "value": "after",
                            "label": root.tr("edit-trigger-timing-after")
                        },
                        {
                            "value": "insteadOf",
                            "label": root.tr("edit-trigger-timing-instead-of")
                        }
                    ];
                }
                onActivated: root.session.triggerTiming = timingCombo.currentValue

                Component.onCompleted: timingCombo.currentIndex = timingCombo.indexOfValue(root.session.triggerTiming)

                Connections {
                    function onTriggerTimingChanged() {
                        timingCombo.currentIndex = timingCombo.indexOfValue(root.session.triggerTiming);
                    }

                    target: root.session
                }
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-trigger-events-heading");
                }
            }

            Label {
                id: eventsDiagnostic

                Layout.fillWidth: true
                visible: eventsDiagnostic.text.length > 0
                wrapMode: Text.WordWrap
                text: root.diagnosticText("events")
            }

            CheckBox {
                id: eventInsertBox

                checked: root.session.eventInsert
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-trigger-event-insert");
                }
                onToggled: root.session.eventInsert = eventInsertBox.checked
            }

            CheckBox {
                id: eventUpdateBox

                checked: root.session.eventUpdate
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-trigger-event-update");
                }
                onToggled: root.session.eventUpdate = eventUpdateBox.checked
            }

            CheckBox {
                id: eventDeleteBox

                checked: root.session.eventDelete
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-trigger-event-delete");
                }
                onToggled: root.session.eventDelete = eventDeleteBox.checked
            }

            CheckBox {
                id: eventTruncateBox

                checked: root.session.eventTruncate
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-trigger-event-truncate");
                }
                onToggled: root.session.eventTruncate = eventTruncateBox.checked
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-trigger-level-label");
                }
            }

            ComboBox {
                id: levelCombo

                Layout.fillWidth: true
                textRole: "label"
                valueRole: "value"
                model: {
                    root.translationBridge.revision;
                    return [
                        {
                            "value": "row",
                            "label": root.tr("edit-trigger-level-row")
                        },
                        {
                            "value": "statement",
                            "label": root.tr("edit-trigger-level-statement")
                        }
                    ];
                }
                onActivated: root.session.triggerLevel = levelCombo.currentValue

                Component.onCompleted: levelCombo.currentIndex = levelCombo.indexOfValue(root.session.triggerLevel)

                Connections {
                    function onTriggerLevelChanged() {
                        levelCombo.currentIndex = levelCombo.indexOfValue(root.session.triggerLevel);
                    }

                    target: root.session
                }
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-trigger-function-label");
                }
            }

            TextField {
                id: functionField

                Layout.fillWidth: true
                text: root.session.triggerFunction
                onTextEdited: root.session.triggerFunction = functionField.text
            }

            Label {
                id: functionDiagnostic

                Layout.fillWidth: true
                visible: functionDiagnostic.text.length > 0
                wrapMode: Text.WordWrap
                text: root.diagnosticText("function")
            }

            CheckBox {
                id: functionExternalBox

                checked: root.session.triggerFunctionExternal
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-trigger-function-external-label");
                }
                onToggled: root.session.triggerFunctionExternal = functionExternalBox.checked
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-trigger-arguments-heading");
                }
            }

            ListView {
                id: argumentsView

                Layout.fillWidth: true
                Layout.preferredHeight: 80
                clip: true
                model: root.argumentIndices
                spacing: 8
                delegate: ColumnLayout {
                    required property var modelData
                    width: argumentsView.width
                    spacing: 2

                    TextField {
                        id: argumentField

                        Layout.fillWidth: true
                        text: {
                            root.session.columnsRevision;
                            return root.session.triggerArgument(modelData);
                        }
                        onTextEdited: root.session.setTriggerArgument(modelData, argumentField.text)
                    }
                }
            }

            RowLayout {
                Button {
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-trigger-add-argument");
                    }
                    onClicked: root.session.addTriggerArgument()
                }

                Button {
                    enabled: root.session.triggerArgumentCount > 0
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-trigger-remove-argument");
                    }
                    onClicked: root.session.removeTriggerArgument(root.session.triggerArgumentCount - 1)
                }
            }

            CheckBox {
                id: updateOfBox

                checked: root.session.updateOfEnabled
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-update-of-label");
                }
                onToggled: root.session.applyUpdateOfEnabled(updateOfBox.checked)
            }

            Label {
                visible: root.session.updateOfEnabled
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-trigger-update-of-columns-heading");
                }
            }

            ListView {
                id: updateOfView

                Layout.fillWidth: true
                Layout.preferredHeight: 120
                clip: true
                visible: root.session.updateOfEnabled
                model: root.updateOfIndices
                spacing: 8
                delegate: ColumnPicker {
                    required property var modelData
                    width: updateOfView.width
                    translationBridge: root.translationBridge
                    session: root.session
                    itemIndex: modelData
                    role: "updateOfColumn"
                    fieldPath: "columns[" + modelData + "]"
                }
            }

            RowLayout {
                visible: root.session.updateOfEnabled

                Button {
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-trigger-add-update-of-column");
                    }
                    onClicked: root.session.addUpdateOfColumn()
                }

                Button {
                    enabled: root.session.updateOfColumnCount > 0
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-trigger-remove-update-of-column");
                    }
                    onClicked: root.session.removeUpdateOfColumn(root.session.updateOfColumnCount - 1)
                }
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-when-expression-label");
                }
            }

            TextField {
                id: whenField

                Layout.fillWidth: true
                text: root.session.whenExpression
                onTextEdited: root.session.whenExpression = whenField.text
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-old-transition-label");
                }
            }

            TextField {
                id: oldTransitionField

                Layout.fillWidth: true
                text: root.session.oldTransitionTableName
                onTextEdited: root.session.oldTransitionTableName = oldTransitionField.text
            }

            Label {
                id: oldTransitionDiagnostic

                Layout.fillWidth: true
                visible: oldTransitionDiagnostic.text.length > 0
                wrapMode: Text.WordWrap
                text: root.diagnosticText("oldTransitionTableName")
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-new-transition-label");
                }
            }

            TextField {
                id: newTransitionField

                Layout.fillWidth: true
                text: root.session.newTransitionTableName
                onTextEdited: root.session.newTransitionTableName = newTransitionField.text
            }

            Label {
                id: newTransitionDiagnostic

                Layout.fillWidth: true
                visible: newTransitionDiagnostic.text.length > 0
                wrapMode: Text.WordWrap
                text: root.diagnosticText("newTransitionTableName")
            }

            CheckBox {
                id: enabledBox

                checked: root.session.triggerEnabled
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-trigger-enabled-label");
                }
                onToggled: root.session.triggerEnabled = enabledBox.checked
            }

            CheckBox {
                id: constraintTriggerBox

                checked: root.session.isConstraintTrigger
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-constraint-trigger-label");
                }
                onToggled: root.session.isConstraintTrigger = constraintTriggerBox.checked
            }

            CheckBox {
                id: deferrableBox

                visible: root.session.isConstraintTrigger
                checked: root.session.deferrable
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-deferrable-label");
                }
                onToggled: root.session.deferrable = deferrableBox.checked
            }

            CheckBox {
                id: initiallyDeferredBox

                visible: root.session.isConstraintTrigger && root.session.deferrable
                checked: root.session.initiallyDeferred
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-initially-deferred-label");
                }
                onToggled: root.session.initiallyDeferred = initiallyDeferredBox.checked
            }

            Label {
                visible: root.session.isConstraintTrigger
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-constraint-table-label");
                }
            }

            TextField {
                id: constraintTableField

                Layout.fillWidth: true
                visible: root.session.isConstraintTrigger
                text: root.session.constraintTable
                onTextEdited: root.session.constraintTable = constraintTableField.text
            }

            Label {
                id: constraintTableDiagnostic

                Layout.fillWidth: true
                visible: constraintTableDiagnostic.text.length > 0
                wrapMode: Text.WordWrap
                text: root.diagnosticText("constraintTable")
            }

            CheckBox {
                id: constraintTableExternalBox

                visible: root.session.isConstraintTrigger
                checked: root.session.constraintTableExternal
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-constraint-table-external-label");
                }
                onToggled: root.session.constraintTableExternal = constraintTableExternalBox.checked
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
