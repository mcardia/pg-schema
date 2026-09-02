import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// One index `columns[]` entry, exclusion `elements[]` entry, or nested
// materialized-view index column (specs/model-editing/tasks.md tasks 19
// and 20). Column vs expression is a view-only toggle; confirm still
// owns validation.
ColumnLayout {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session
    required property int elementIndex
    property bool showOperator: false
    property int matViewIndex: -1

    spacing: 8

    function tr(key, args) {
        root.translationBridge.revision;
        return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
    }

    function isMatView() {
        return root.matViewIndex >= 0;
    }

    function usesExpression() {
        root.session.columnsRevision;
        if (root.isMatView())
            return root.session.matViewIndexColumnUsesExpression(root.matViewIndex, root.elementIndex);
        if (root.showOperator)
            return root.session.exclusionElementUsesExpression(root.elementIndex);
        return root.session.indexColumnUsesExpression(root.elementIndex);
    }

    function setUsesExpression(uses) {
        if (root.isMatView())
            root.session.setMatViewIndexColumnUsesExpression(root.matViewIndex, root.elementIndex, uses);
        else if (root.showOperator)
            root.session.setExclusionElementUsesExpression(root.elementIndex, uses);
        else
            root.session.setIndexColumnUsesExpression(root.elementIndex, uses);
    }

    function currentExpression() {
        root.session.columnsRevision;
        if (root.isMatView())
            return root.session.matViewIndexColumnExpression(root.matViewIndex, root.elementIndex);
        if (root.showOperator)
            return root.session.exclusionElementExpression(root.elementIndex);
        return root.session.indexColumnExpression(root.elementIndex);
    }

    function setExpression(value) {
        if (root.isMatView())
            root.session.setMatViewIndexColumnExpression(root.matViewIndex, root.elementIndex, value);
        else if (root.showOperator)
            root.session.setExclusionElementExpression(root.elementIndex, value);
        else
            root.session.setIndexColumnExpression(root.elementIndex, value);
    }

    function currentOperatorClass() {
        root.session.columnsRevision;
        if (root.isMatView())
            return root.session.matViewIndexColumnOperatorClass(root.matViewIndex, root.elementIndex);
        if (root.showOperator)
            return root.session.exclusionElementOperatorClass(root.elementIndex);
        return root.session.indexColumnOperatorClass(root.elementIndex);
    }

    function setOperatorClass(value) {
        if (root.isMatView())
            root.session.setMatViewIndexColumnOperatorClass(root.matViewIndex, root.elementIndex, value);
        else if (root.showOperator)
            root.session.setExclusionElementOperatorClass(root.elementIndex, value);
        else
            root.session.setIndexColumnOperatorClass(root.elementIndex, value);
    }

    function currentOperatorClassParameters() {
        root.session.columnsRevision;
        if (root.isMatView())
            return root.session.matViewIndexColumnOperatorClassParameters(root.matViewIndex, root.elementIndex);
        if (root.showOperator)
            return root.session.exclusionElementOperatorClassParameters(root.elementIndex);
        return root.session.indexColumnOperatorClassParameters(root.elementIndex);
    }

    function setOperatorClassParameters(value) {
        if (root.isMatView())
            root.session.setMatViewIndexColumnOperatorClassParameters(root.matViewIndex, root.elementIndex, value);
        else if (root.showOperator)
            root.session.setExclusionElementOperatorClassParameters(root.elementIndex, value);
        else
            root.session.setIndexColumnOperatorClassParameters(root.elementIndex, value);
    }

    function currentSortOrder() {
        root.session.columnsRevision;
        if (root.isMatView())
            return root.session.matViewIndexColumnSortOrder(root.matViewIndex, root.elementIndex);
        if (root.showOperator)
            return root.session.exclusionElementSortOrder(root.elementIndex);
        return root.session.indexColumnSortOrder(root.elementIndex);
    }

    function setSortOrder(value) {
        if (root.isMatView())
            root.session.setMatViewIndexColumnSortOrder(root.matViewIndex, root.elementIndex, value);
        else if (root.showOperator)
            root.session.setExclusionElementSortOrder(root.elementIndex, value);
        else
            root.session.setIndexColumnSortOrder(root.elementIndex, value);
    }

    function currentNullsOrder() {
        root.session.columnsRevision;
        if (root.isMatView())
            return root.session.matViewIndexColumnNullsOrder(root.matViewIndex, root.elementIndex);
        if (root.showOperator)
            return root.session.exclusionElementNullsOrder(root.elementIndex);
        return root.session.indexColumnNullsOrder(root.elementIndex);
    }

    function setNullsOrder(value) {
        if (root.isMatView())
            root.session.setMatViewIndexColumnNullsOrder(root.matViewIndex, root.elementIndex, value);
        else if (root.showOperator)
            root.session.setExclusionElementNullsOrder(root.elementIndex, value);
        else
            root.session.setIndexColumnNullsOrder(root.elementIndex, value);
    }

    function currentCollation() {
        root.session.columnsRevision;
        if (root.isMatView())
            return root.session.matViewIndexColumnCollation(root.matViewIndex, root.elementIndex);
        if (root.showOperator)
            return root.session.exclusionElementCollation(root.elementIndex);
        return root.session.indexColumnCollation(root.elementIndex);
    }

    function setCollation(value) {
        if (root.isMatView())
            root.session.setMatViewIndexColumnCollation(root.matViewIndex, root.elementIndex, value);
        else if (root.showOperator)
            root.session.setExclusionElementCollation(root.elementIndex, value);
        else
            root.session.setIndexColumnCollation(root.elementIndex, value);
    }

    function pickerRole() {
        if (root.isMatView())
            return "matViewIndexColumn";
        return root.showOperator ? "exclusionElement" : "indexColumn";
    }

    function pickerFieldPath() {
        if (root.isMatView())
            return "indexes[" + root.matViewIndex + "].columns[" + root.elementIndex + "]";
        return "columns[" + root.elementIndex + "]";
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
        onActivated: root.setUsesExpression(targetCombo.currentValue === "expression")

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
        parentIndex: root.matViewIndex
        role: root.pickerRole()
        fieldPath: root.pickerFieldPath()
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
        text: root.currentExpression()
        onTextEdited: root.setExpression(expressionField.text)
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
        text: root.currentOperatorClass()
        onTextEdited: root.setOperatorClass(operatorClassField.text)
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
        text: root.currentOperatorClassParameters()
        onTextEdited: root.setOperatorClassParameters(operatorClassParametersField.text)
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
        onActivated: root.setSortOrder(sortCombo.currentValue)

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
        onActivated: root.setNullsOrder(nullsCombo.currentValue)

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
        text: root.currentCollation()
        onTextEdited: root.setCollation(collationField.text)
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
