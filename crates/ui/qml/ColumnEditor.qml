import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Column editor panel (specs/model-editing/tasks.md task 18). Composes
// the shared identifier field and type picker; QML is view-only
// (docs/standards/QT-QML.md). Nested FieldPaths are `columns[N].…`.
// SerialAndGenerated is surfaced on the dataType path after confirm.
ColumnLayout {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session
    required property int columnIndex

    readonly property string namePath: "columns[" + root.columnIndex + "].name"
    readonly property string dataTypePath: "columns[" + root.columnIndex + "].dataType"

    spacing: 8

    function tr(key, args) {
        root.translationBridge.revision;
        return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
    }

    function generationKind() {
        root.session.columnsRevision;
        return root.session.columnGenerationKind(root.columnIndex);
    }

    IdentifierField {
        Layout.fillWidth: true
        translationBridge: root.translationBridge
        session: root.session
        columnIndex: root.columnIndex
        fieldPath: root.namePath
    }

    TypePicker {
        Layout.fillWidth: true
        translationBridge: root.translationBridge
        session: root.session
        columnIndex: root.columnIndex
    }

    Label {
        id: dataTypeDiagnostic

        Layout.fillWidth: true
        visible: dataTypeDiagnostic.text.length > 0
        wrapMode: Text.WordWrap
        text: {
            root.session.diagnosticsRevision;
            root.translationBridge.revision;
            const key = root.session.diagnosticKey(root.dataTypePath);
            if (key.length === 0)
                return "";
            return root.tr(key, root.session.diagnosticArgs(root.dataTypePath));
        }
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
        text: {
            root.session.columnsRevision;
            return root.session.columnCollation(root.columnIndex);
        }
        onTextEdited: root.session.setColumnCollation(root.columnIndex, collationField.text)
    }

    CheckBox {
        id: notNullBox

        checked: {
            root.session.columnsRevision;
            return root.session.columnNotNull(root.columnIndex);
        }
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-not-null-label");
        }
        onToggled: root.session.setColumnNotNull(root.columnIndex, notNullBox.checked)
    }

    Label {
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-generation-label");
        }
    }

    ComboBox {
        id: generationCombo

        Layout.fillWidth: true
        textRole: "label"
        valueRole: "value"
        model: {
            root.translationBridge.revision;
            return [
                {
                    "value": "none",
                    "label": root.tr("edit-generation-none")
                },
                {
                    "value": "default",
                    "label": root.tr("edit-generation-default")
                },
                {
                    "value": "identity",
                    "label": root.tr("edit-generation-identity")
                },
                {
                    "value": "generated",
                    "label": root.tr("edit-generation-generated")
                }
            ];
        }
        onActivated: root.session.setColumnGenerationKind(root.columnIndex, generationCombo.currentValue)

        Component.onCompleted: generationCombo.currentIndex = generationCombo.indexOfValue(root.generationKind())

        Connections {
            function onColumnsRevisionChanged() {
                generationCombo.currentIndex = generationCombo.indexOfValue(root.generationKind());
            }

            target: root.session
        }
    }

    Label {
        visible: root.generationKind() === "default"
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-default-expression-label");
        }
    }

    TextField {
        id: defaultExpressionField

        Layout.fillWidth: true
        visible: root.generationKind() === "default"
        text: {
            root.session.columnsRevision;
            return root.session.columnDefaultExpression(root.columnIndex);
        }
        onTextEdited: root.session.setColumnDefaultExpression(root.columnIndex, defaultExpressionField.text)
    }

    Label {
        visible: root.generationKind() === "identity"
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-identity-generation-label");
        }
    }

    ComboBox {
        id: identityModeCombo

        Layout.fillWidth: true
        visible: root.generationKind() === "identity"
        textRole: "label"
        valueRole: "value"
        model: {
            root.translationBridge.revision;
            return [
                {
                    "value": "always",
                    "label": root.tr("edit-identity-always")
                },
                {
                    "value": "byDefault",
                    "label": root.tr("edit-identity-by-default")
                }
            ];
        }
        onActivated: root.session.setColumnIdentityGeneration(root.columnIndex, identityModeCombo.currentValue)

        Component.onCompleted: identityModeCombo.currentIndex = identityModeCombo.indexOfValue(root.session.columnIdentityGeneration(root.columnIndex) || "always")

        Connections {
            function onColumnsRevisionChanged() {
                identityModeCombo.currentIndex = identityModeCombo.indexOfValue(root.session.columnIdentityGeneration(root.columnIndex) || "always");
            }

            target: root.session
        }
    }

    Label {
        visible: root.generationKind() === "identity"
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-identity-sequence-heading");
        }
    }

    Label {
        visible: root.generationKind() === "identity"
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-identity-sequence-data-type-label");
        }
    }

    TextField {
        id: identitySeqTypeField

        Layout.fillWidth: true
        visible: root.generationKind() === "identity"
        text: {
            root.session.columnsRevision;
            return root.session.columnIdentitySequenceDataType(root.columnIndex);
        }
        onTextEdited: root.session.setColumnIdentitySequenceDataType(root.columnIndex, identitySeqTypeField.text)
    }

    CheckBox {
        id: identitySeqUnloggedBox

        visible: root.generationKind() === "identity"
        checked: {
            root.session.columnsRevision;
            return root.session.columnIdentitySequenceUnlogged(root.columnIndex);
        }
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-identity-sequence-unlogged-label");
        }
        onToggled: root.session.setColumnIdentitySequenceUnlogged(root.columnIndex, identitySeqUnloggedBox.checked)
    }

    Label {
        visible: root.generationKind() === "identity"
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-identity-sequence-start-label");
        }
    }

    TextField {
        id: identityStartField

        Layout.fillWidth: true
        visible: root.generationKind() === "identity"
        text: {
            root.session.columnsRevision;
            return root.session.columnIdentitySequenceStart(root.columnIndex);
        }
        onTextEdited: root.session.setColumnIdentitySequenceStart(root.columnIndex, identityStartField.text)
    }

    Label {
        visible: root.generationKind() === "identity"
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-identity-sequence-increment-label");
        }
    }

    TextField {
        id: identityIncrementField

        Layout.fillWidth: true
        visible: root.generationKind() === "identity"
        text: {
            root.session.columnsRevision;
            return root.session.columnIdentitySequenceIncrement(root.columnIndex);
        }
        onTextEdited: root.session.setColumnIdentitySequenceIncrement(root.columnIndex, identityIncrementField.text)
    }

    Label {
        visible: root.generationKind() === "identity"
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-identity-sequence-min-label");
        }
    }

    TextField {
        id: identityMinField

        Layout.fillWidth: true
        visible: root.generationKind() === "identity"
        text: {
            root.session.columnsRevision;
            return root.session.columnIdentitySequenceMin(root.columnIndex);
        }
        onTextEdited: root.session.setColumnIdentitySequenceMin(root.columnIndex, identityMinField.text)
    }

    Label {
        visible: root.generationKind() === "identity"
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-identity-sequence-max-label");
        }
    }

    TextField {
        id: identityMaxField

        Layout.fillWidth: true
        visible: root.generationKind() === "identity"
        text: {
            root.session.columnsRevision;
            return root.session.columnIdentitySequenceMax(root.columnIndex);
        }
        onTextEdited: root.session.setColumnIdentitySequenceMax(root.columnIndex, identityMaxField.text)
    }

    Label {
        visible: root.generationKind() === "identity"
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-identity-sequence-cache-label");
        }
    }

    TextField {
        id: identityCacheField

        Layout.fillWidth: true
        visible: root.generationKind() === "identity"
        text: {
            root.session.columnsRevision;
            return root.session.columnIdentitySequenceCache(root.columnIndex);
        }
        onTextEdited: root.session.setColumnIdentitySequenceCache(root.columnIndex, identityCacheField.text)
    }

    CheckBox {
        id: identityCycleBox

        visible: root.generationKind() === "identity"
        checked: {
            root.session.columnsRevision;
            return root.session.columnIdentitySequenceCycle(root.columnIndex);
        }
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-identity-sequence-cycle-label");
        }
        onToggled: root.session.setColumnIdentitySequenceCycle(root.columnIndex, identityCycleBox.checked)
    }

    Label {
        visible: root.generationKind() === "generated"
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-generated-expression-label");
        }
    }

    TextField {
        id: generatedExpressionField

        Layout.fillWidth: true
        visible: root.generationKind() === "generated"
        text: {
            root.session.columnsRevision;
            return root.session.columnGeneratedExpression(root.columnIndex);
        }
        onTextEdited: root.session.setColumnGeneratedExpression(root.columnIndex, generatedExpressionField.text)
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
        text: {
            root.session.columnsRevision;
            return root.session.columnComment(root.columnIndex);
        }
        onTextEdited: root.session.setColumnComment(root.columnIndex, commentField.text)
    }
}
