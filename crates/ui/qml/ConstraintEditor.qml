pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Constraint structured editor (specs/model-editing/tasks.md task 19).
// Kind-dependent fields follow model-files.md. Confirm is the only
// validate/apply decision; cancel does not call it. TypePicker is not
// used for constraint kind.
Dialog {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session

    modal: true
    standardButtons: Dialog.NoButton
    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr("edit-constraint-editor-title");
    }

    readonly property string kind: root.session.constraintKind
    readonly property var keyColumnIndices: {
        const n = root.session.constraintColumnCount;
        const out = [];
        for (let i = 0; i < n; i++)
            out.push(i);
        return out;
    }
    readonly property var includeIndices: {
        const n = root.session.constraintIncludeCount;
        const out = [];
        for (let i = 0; i < n; i++)
            out.push(i);
        return out;
    }
    readonly property var referencedIndices: {
        const n = root.session.referencedColumnCount;
        const out = [];
        for (let i = 0; i < n; i++)
            out.push(i);
        return out;
    }
    readonly property var onDeleteSetIndices: {
        const n = root.session.onDeleteSetColumnCount;
        const out = [];
        for (let i = 0; i < n; i++)
            out.push(i);
        return out;
    }
    readonly property var exclusionIndices: {
        const n = root.session.exclusionElementCount;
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

    function showsKeyColumns() {
        return root.kind === "primaryKey" || root.kind === "unique" || root.kind === "foreignKey";
    }

    function showsInclude() {
        return root.kind === "primaryKey" || root.kind === "unique" || root.kind === "exclusion";
    }

    function showsDeferrable() {
        return root.kind !== "check";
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
                    return root.tr("edit-field-constraint-kind-label");
                }
            }

            ComboBox {
                id: kindCombo

                Layout.fillWidth: true
                textRole: "label"
                valueRole: "value"
                model: {
                    root.translationBridge.revision;
                    return [
                        {
                            "value": "primaryKey",
                            "label": root.tr("edit-constraint-kind-primary-key")
                        },
                        {
                            "value": "unique",
                            "label": root.tr("edit-constraint-kind-unique")
                        },
                        {
                            "value": "foreignKey",
                            "label": root.tr("edit-constraint-kind-foreign-key")
                        },
                        {
                            "value": "check",
                            "label": root.tr("edit-constraint-kind-check")
                        },
                        {
                            "value": "exclusion",
                            "label": root.tr("edit-constraint-kind-exclusion")
                        }
                    ];
                }
                onActivated: root.session.applyConstraintKind(kindCombo.currentValue)

                Component.onCompleted: kindCombo.currentIndex = kindCombo.indexOfValue(root.session.constraintKind)

                Connections {
                    function onConstraintKindChanged() {
                        kindCombo.currentIndex = kindCombo.indexOfValue(root.session.constraintKind);
                    }

                    target: root.session
                }
            }

            Label {
                visible: root.showsKeyColumns()
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-constraint-columns-heading");
                }
            }

            ListView {
                id: keyColumnsView

                Layout.fillWidth: true
                Layout.preferredHeight: 120
                clip: true
                visible: root.showsKeyColumns()
                model: root.keyColumnIndices
                spacing: 8
                delegate: ColumnPicker {
                    required property var modelData
                    width: keyColumnsView.width
                    translationBridge: root.translationBridge
                    session: root.session
                    itemIndex: modelData
                    role: "constraintColumn"
                    fieldPath: "columns[" + modelData + "]"
                }
            }

            RowLayout {
                visible: root.showsKeyColumns()

                Button {
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-constraint-add-column");
                    }
                    onClicked: root.session.addConstraintColumn()
                }

                Button {
                    enabled: root.session.constraintColumnCount > 0
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-constraint-remove-column");
                    }
                    onClicked: root.session.removeConstraintColumn(root.session.constraintColumnCount - 1)
                }
            }

            Label {
                visible: root.showsInclude()
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-constraint-include-heading");
                }
            }

            ListView {
                id: includeView

                Layout.fillWidth: true
                Layout.preferredHeight: 80
                clip: true
                visible: root.showsInclude()
                model: root.includeIndices
                spacing: 8
                delegate: ColumnPicker {
                    required property var modelData
                    width: includeView.width
                    translationBridge: root.translationBridge
                    session: root.session
                    itemIndex: modelData
                    role: "constraintInclude"
                    fieldPath: "include[" + modelData + "]"
                }
            }

            RowLayout {
                visible: root.showsInclude()

                Button {
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-constraint-add-include");
                    }
                    onClicked: root.session.addConstraintInclude()
                }

                Button {
                    enabled: root.session.constraintIncludeCount > 0
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-constraint-remove-include");
                    }
                    onClicked: root.session.removeConstraintInclude(root.session.constraintIncludeCount - 1)
                }
            }

            CheckBox {
                id: nullsNotDistinctBox

                visible: root.kind === "unique"
                checked: root.session.nullsNotDistinct
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-nulls-not-distinct-label");
                }
                onToggled: root.session.nullsNotDistinct = nullsNotDistinctBox.checked
            }

            Label {
                visible: root.kind === "foreignKey"
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-referenced-table-label");
                }
            }

            TextField {
                id: referencedTableField

                Layout.fillWidth: true
                visible: root.kind === "foreignKey"
                text: root.session.referencedTable
                onTextEdited: root.session.referencedTable = referencedTableField.text
            }

            Label {
                id: referencedTableDiagnostic

                Layout.fillWidth: true
                visible: referencedTableDiagnostic.text.length > 0
                wrapMode: Text.WordWrap
                text: {
                    root.session.diagnosticsRevision;
                    root.translationBridge.revision;
                    const key = root.session.diagnosticKey("referencedTable");
                    if (key.length === 0)
                        return "";
                    return root.tr(key, root.session.diagnosticArgs("referencedTable"));
                }
            }

            CheckBox {
                id: referencedExternalBox

                visible: root.kind === "foreignKey"
                checked: root.session.referencedExternal
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-referenced-external-label");
                }
                onToggled: root.session.referencedExternal = referencedExternalBox.checked
            }

            Label {
                visible: root.kind === "foreignKey"
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-referenced-columns-heading");
                }
            }

            ListView {
                id: referencedView

                Layout.fillWidth: true
                Layout.preferredHeight: 80
                clip: true
                visible: root.kind === "foreignKey"
                model: root.referencedIndices
                spacing: 8
                delegate: ColumnPicker {
                    required property var modelData
                    width: referencedView.width
                    translationBridge: root.translationBridge
                    session: root.session
                    itemIndex: modelData
                    role: "referencedColumn"
                    fieldPath: "referencedColumns[" + modelData + "]"
                }
            }

            RowLayout {
                visible: root.kind === "foreignKey"

                Button {
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-constraint-add-referenced-column");
                    }
                    onClicked: root.session.addReferencedColumn()
                }

                Button {
                    enabled: root.session.referencedColumnCount > 0
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-constraint-remove-referenced-column");
                    }
                    onClicked: root.session.removeReferencedColumn(root.session.referencedColumnCount - 1)
                }
            }

            Label {
                visible: root.kind === "foreignKey"
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-on-delete-label");
                }
            }

            ComboBox {
                id: onDeleteCombo

                Layout.fillWidth: true
                visible: root.kind === "foreignKey"
                textRole: "label"
                valueRole: "value"
                model: {
                    root.translationBridge.revision;
                    return [
                        {
                            "value": "noAction",
                            "label": root.tr("edit-referential-no-action")
                        },
                        {
                            "value": "restrict",
                            "label": root.tr("edit-referential-restrict")
                        },
                        {
                            "value": "cascade",
                            "label": root.tr("edit-referential-cascade")
                        },
                        {
                            "value": "setNull",
                            "label": root.tr("edit-referential-set-null")
                        },
                        {
                            "value": "setDefault",
                            "label": root.tr("edit-referential-set-default")
                        }
                    ];
                }
                onActivated: root.session.onDelete = onDeleteCombo.currentValue

                Component.onCompleted: onDeleteCombo.currentIndex = onDeleteCombo.indexOfValue(root.session.onDelete)

                Connections {
                    function onOnDeleteChanged() {
                        onDeleteCombo.currentIndex = onDeleteCombo.indexOfValue(root.session.onDelete);
                    }

                    target: root.session
                }
            }

            Label {
                visible: root.kind === "foreignKey" && (root.session.onDelete === "setNull" || root.session.onDelete === "setDefault")
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-on-delete-set-columns-heading");
                }
            }

            ListView {
                id: onDeleteSetView

                Layout.fillWidth: true
                Layout.preferredHeight: 80
                clip: true
                visible: root.kind === "foreignKey" && (root.session.onDelete === "setNull" || root.session.onDelete === "setDefault")
                model: root.onDeleteSetIndices
                spacing: 8
                delegate: ColumnPicker {
                    required property var modelData
                    width: onDeleteSetView.width
                    translationBridge: root.translationBridge
                    session: root.session
                    itemIndex: modelData
                    role: "onDeleteSetColumn"
                }
            }

            RowLayout {
                visible: root.kind === "foreignKey" && (root.session.onDelete === "setNull" || root.session.onDelete === "setDefault")

                Button {
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-constraint-add-on-delete-set-column");
                    }
                    onClicked: root.session.addOnDeleteSetColumn()
                }

                Button {
                    enabled: root.session.onDeleteSetColumnCount > 0
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-constraint-remove-on-delete-set-column");
                    }
                    onClicked: root.session.removeOnDeleteSetColumn(root.session.onDeleteSetColumnCount - 1)
                }
            }

            Label {
                visible: root.kind === "foreignKey"
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-on-update-label");
                }
            }

            ComboBox {
                id: onUpdateCombo

                Layout.fillWidth: true
                visible: root.kind === "foreignKey"
                textRole: "label"
                valueRole: "value"
                model: {
                    root.translationBridge.revision;
                    return [
                        {
                            "value": "noAction",
                            "label": root.tr("edit-referential-no-action")
                        },
                        {
                            "value": "restrict",
                            "label": root.tr("edit-referential-restrict")
                        },
                        {
                            "value": "cascade",
                            "label": root.tr("edit-referential-cascade")
                        },
                        {
                            "value": "setNull",
                            "label": root.tr("edit-referential-set-null")
                        },
                        {
                            "value": "setDefault",
                            "label": root.tr("edit-referential-set-default")
                        }
                    ];
                }
                onActivated: root.session.onUpdate = onUpdateCombo.currentValue

                Component.onCompleted: onUpdateCombo.currentIndex = onUpdateCombo.indexOfValue(root.session.onUpdate)

                Connections {
                    function onOnUpdateChanged() {
                        onUpdateCombo.currentIndex = onUpdateCombo.indexOfValue(root.session.onUpdate);
                    }

                    target: root.session
                }
            }

            Label {
                visible: root.kind === "foreignKey"
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-match-type-label");
                }
            }

            ComboBox {
                id: matchCombo

                Layout.fillWidth: true
                visible: root.kind === "foreignKey"
                textRole: "label"
                valueRole: "value"
                model: {
                    root.translationBridge.revision;
                    return [
                        {
                            "value": "simple",
                            "label": root.tr("edit-match-simple")
                        },
                        {
                            "value": "full",
                            "label": root.tr("edit-match-full")
                        },
                        {
                            "value": "partial",
                            "label": root.tr("edit-match-partial")
                        }
                    ];
                }
                onActivated: root.session.matchType = matchCombo.currentValue

                Component.onCompleted: matchCombo.currentIndex = matchCombo.indexOfValue(root.session.matchType)

                Connections {
                    function onMatchTypeChanged() {
                        matchCombo.currentIndex = matchCombo.indexOfValue(root.session.matchType);
                    }

                    target: root.session
                }
            }

            CheckBox {
                id: fkNotValidBox

                visible: root.kind === "foreignKey"
                checked: root.session.notValid
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-not-valid-label");
                }
                onToggled: root.session.notValid = fkNotValidBox.checked
            }

            Label {
                visible: root.kind === "check"
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-check-expression-label");
                }
            }

            TextField {
                id: checkExpressionField

                Layout.fillWidth: true
                visible: root.kind === "check"
                text: root.session.checkExpression
                onTextEdited: root.session.checkExpression = checkExpressionField.text
            }

            Label {
                id: checkExpressionDiagnostic

                Layout.fillWidth: true
                visible: checkExpressionDiagnostic.text.length > 0
                wrapMode: Text.WordWrap
                text: root.diagnosticText("expression")
            }

            CheckBox {
                id: checkNotValidBox

                visible: root.kind === "check"
                checked: root.session.notValid
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-not-valid-label");
                }
                onToggled: root.session.notValid = checkNotValidBox.checked
            }

            CheckBox {
                id: noInheritBox

                visible: root.kind === "check"
                checked: root.session.noInherit
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-no-inherit-label");
                }
                onToggled: root.session.noInherit = noInheritBox.checked
            }

            Label {
                visible: root.kind === "exclusion"
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-using-label");
                }
            }

            TextField {
                id: usingField

                Layout.fillWidth: true
                visible: root.kind === "exclusion"
                text: root.session.accessMethod
                onTextEdited: root.session.accessMethod = usingField.text
            }

            Label {
                id: usingDiagnostic

                Layout.fillWidth: true
                visible: usingDiagnostic.text.length > 0
                wrapMode: Text.WordWrap
                text: root.diagnosticText("using")
            }

            Label {
                visible: root.kind === "exclusion"
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-exclusion-elements-heading");
                }
            }

            ListView {
                id: exclusionView

                Layout.fillWidth: true
                Layout.preferredHeight: 280
                clip: true
                visible: root.kind === "exclusion"
                model: root.exclusionIndices
                spacing: 12
                delegate: IndexElementEditor {
                    required property var modelData
                    width: exclusionView.width
                    translationBridge: root.translationBridge
                    session: root.session
                    elementIndex: modelData
                    showOperator: true
                }
            }

            RowLayout {
                visible: root.kind === "exclusion"

                Button {
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-constraint-add-element");
                    }
                    onClicked: root.session.addExclusionElement()
                }

                Button {
                    enabled: root.session.exclusionElementCount > 0
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-constraint-remove-element");
                    }
                    onClicked: root.session.removeExclusionElement(root.session.exclusionElementCount - 1)
                }
            }

            Label {
                visible: root.kind === "exclusion"
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-predicate-label");
                }
            }

            TextField {
                id: predicateField

                Layout.fillWidth: true
                visible: root.kind === "exclusion"
                text: root.session.predicate
                onTextEdited: root.session.predicate = predicateField.text
            }

            CheckBox {
                id: deferrableBox

                visible: root.showsDeferrable()
                checked: root.session.deferrable
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-deferrable-label");
                }
                onToggled: root.session.deferrable = deferrableBox.checked
            }

            CheckBox {
                id: initiallyDeferredBox

                visible: root.showsDeferrable() && root.session.deferrable
                checked: root.session.initiallyDeferred
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-initially-deferred-label");
                }
                onToggled: root.session.initiallyDeferred = initiallyDeferredBox.checked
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
