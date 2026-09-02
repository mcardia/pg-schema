import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// One index `columns[]` entry or exclusion `elements[]` entry
// (specs/model-editing/tasks.md task 19). Column vs expression is a
// view-only toggle; confirm still owns validation.
ColumnLayout {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session
    required property int elementIndex
    property bool showOperator: false

    spacing: 8

    function tr(key, args) {
        root.translationBridge.revision;
        return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
    }

    function usesExpression() {
        root.session.columnsRevision;
        if (root.showOperator)
            return root.session.exclusionElementUsesExpression(root.elementIndex);
        return root.session.indexColumnUsesExpression(root.elementIndex);
    }

    function currentSortOrder() {
        root.session.columnsRevision;
        return root.showOperator ? root.session.exclusionElementSortOrder(root.elementIndex) : root.session.indexColumnSortOrder(root.elementIndex);
    }

    function currentNullsOrder() {
        root.session.columnsRevision;
        return root.showOperator ? root.session.exclusionElementNullsOrder(root.elementIndex) : root.session.indexColumnNullsOrder(root.elementIndex);
    }

    Label {
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-element-target-label");
        }
    }

    ComboBox {
        id: targetCombo

        Layout.fillWidth: true
        textRole: "label"
        valueRole: "value"
        model: {
            root.translationBridge.revision;
            return [
                {
                    "value": "column",
                    "label": root.tr("edit-element-target-column")
                },
                {
                    "value": "expression",
                    "label": root.tr("edit-element-target-expression")
                }
            ];
        }
        onActivated: {
            const uses = targetCombo.currentValue === "expression";
            if (root.showOperator)
                root.session.setExclusionElementUsesExpression(root.elementIndex, uses);
            else
                root.session.setIndexColumnUsesExpression(root.elementIndex, uses);
        }

        Component.onCompleted: targetCombo.currentIndex = targetCombo.indexOfValue(root.usesExpression() ? "expression" : "column")

        Connections {
            function onColumnsRevisionChanged() {
                targetCombo.currentIndex = targetCombo.indexOfValue(root.usesExpression() ? "expression" : "column");
            }

            target: root.session
        }
    }

    ColumnPicker {
        visible: !root.usesExpression()
        Layout.fillWidth: true
        translationBridge: root.translationBridge
        session: root.session
        itemIndex: root.elementIndex
        role: root.showOperator ? "exclusionElement" : "indexColumn"
        fieldPath: "columns[" + root.elementIndex + "]"
    }

    Label {
        visible: root.usesExpression()
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-expression-label");
        }
    }

    TextField {
        id: expressionField

        Layout.fillWidth: true
        visible: root.usesExpression()
        text: {
            root.session.columnsRevision;
            return root.showOperator ? root.session.exclusionElementExpression(root.elementIndex) : root.session.indexColumnExpression(root.elementIndex);
        }
        onTextEdited: {
            if (root.showOperator)
                root.session.setExclusionElementExpression(root.elementIndex, expressionField.text);
            else
                root.session.setIndexColumnExpression(root.elementIndex, expressionField.text);
        }
    }

    Label {
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-operator-class-label");
        }
    }

    TextField {
        id: operatorClassField

        Layout.fillWidth: true
        text: {
            root.session.columnsRevision;
            return root.showOperator ? root.session.exclusionElementOperatorClass(root.elementIndex) : root.session.indexColumnOperatorClass(root.elementIndex);
        }
        onTextEdited: {
            if (root.showOperator)
                root.session.setExclusionElementOperatorClass(root.elementIndex, operatorClassField.text);
            else
                root.session.setIndexColumnOperatorClass(root.elementIndex, operatorClassField.text);
        }
    }

    Label {
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-operator-class-parameters-label");
        }
    }

    TextField {
        id: operatorClassParametersField

        Layout.fillWidth: true
        text: {
            root.session.columnsRevision;
            return root.showOperator ? root.session.exclusionElementOperatorClassParameters(root.elementIndex) : root.session.indexColumnOperatorClassParameters(root.elementIndex);
        }
        onTextEdited: {
            if (root.showOperator)
                root.session.setExclusionElementOperatorClassParameters(root.elementIndex, operatorClassParametersField.text);
            else
                root.session.setIndexColumnOperatorClassParameters(root.elementIndex, operatorClassParametersField.text);
        }
    }

    Label {
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-sort-order-label");
        }
    }

    ComboBox {
        id: sortCombo

        Layout.fillWidth: true
        textRole: "label"
        valueRole: "value"
        model: {
            root.translationBridge.revision;
            return [
                {
                    "value": "",
                    "label": root.tr("edit-sort-order-default")
                },
                {
                    "value": "asc",
                    "label": root.tr("edit-sort-order-asc")
                },
                {
                    "value": "desc",
                    "label": root.tr("edit-sort-order-desc")
                }
            ];
        }
        onActivated: {
            const value = sortCombo.currentValue;
            if (root.showOperator)
                root.session.setExclusionElementSortOrder(root.elementIndex, value);
            else
                root.session.setIndexColumnSortOrder(root.elementIndex, value);
        }

        Component.onCompleted: sortCombo.currentIndex = sortCombo.indexOfValue(root.currentSortOrder())

        Connections {
            function onColumnsRevisionChanged() {
                sortCombo.currentIndex = sortCombo.indexOfValue(root.currentSortOrder());
            }

            target: root.session
        }
    }

    Label {
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-nulls-order-label");
        }
    }

    ComboBox {
        id: nullsCombo

        Layout.fillWidth: true
        textRole: "label"
        valueRole: "value"
        model: {
            root.translationBridge.revision;
            return [
                {
                    "value": "",
                    "label": root.tr("edit-nulls-order-default")
                },
                {
                    "value": "first",
                    "label": root.tr("edit-nulls-order-first")
                },
                {
                    "value": "last",
                    "label": root.tr("edit-nulls-order-last")
                }
            ];
        }
        onActivated: {
            const value = nullsCombo.currentValue;
            if (root.showOperator)
                root.session.setExclusionElementNullsOrder(root.elementIndex, value);
            else
                root.session.setIndexColumnNullsOrder(root.elementIndex, value);
        }

        Component.onCompleted: nullsCombo.currentIndex = nullsCombo.indexOfValue(root.currentNullsOrder())

        Connections {
            function onColumnsRevisionChanged() {
                nullsCombo.currentIndex = nullsCombo.indexOfValue(root.currentNullsOrder());
            }

            target: root.session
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
            return root.showOperator ? root.session.exclusionElementCollation(root.elementIndex) : root.session.indexColumnCollation(root.elementIndex);
        }
        onTextEdited: {
            if (root.showOperator)
                root.session.setExclusionElementCollation(root.elementIndex, collationField.text);
            else
                root.session.setIndexColumnCollation(root.elementIndex, collationField.text);
        }
    }

    Label {
        visible: root.showOperator
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-operator-label");
        }
    }

    TextField {
        id: operatorField

        Layout.fillWidth: true
        visible: root.showOperator
        text: {
            root.session.columnsRevision;
            return root.session.exclusionElementOperator(root.elementIndex);
        }
        onTextEdited: root.session.setExclusionElementOperator(root.elementIndex, operatorField.text)
    }
}
