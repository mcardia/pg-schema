import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Shared column picker (specs/model-editing/tasks.md tasks 17, 19, and 20).
// The column list is the parent table's columns as exposed by the
// edit-session bridge — QML does not walk the model itself. Indexed
// `role` bindings cover constraint/index column lists; the default
// (empty role) still writes `selectedColumn`.
ColumnLayout {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session
    property int itemIndex: -1
    property int parentIndex: -1
    property string role: ""
    property string fieldPath: ""

    spacing: 2

    function tr(key, args) {
        root.translationBridge.revision;
        return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
    }

    Label {
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-column-label");
        }
    }

    ComboBox {
        id: columnCombo

        Layout.fillWidth: true
        editable: root.role === "referencedColumn"
        model: {
            if (root.role === "referencedColumn") {
                root.session.referencedTable;
                root.session.referencedExternal;
                return root.session.referencedColumnNames();
            }
            return root.session.columnNames;
        }
        onActivated: root.writeToSession()
        onAccepted: root.writeToSession()

        Component.onCompleted: root.syncFromSession()

        Connections {
            function onSelectedColumnChanged() {
                root.syncFromSession();
            }
            function onColumnNamesChanged() {
                root.syncFromSession();
            }
            function onReferencedTableChanged() {
                if (root.role === "referencedColumn")
                    root.syncFromSession();
            }
            function onReferencedExternalChanged() {
                if (root.role === "referencedColumn")
                    root.syncFromSession();
            }
            function onColumnsRevisionChanged() {
                root.syncFromSession();
            }

            target: root.session
        }
    }

    Label {
        id: diagnosticLabel

        Layout.fillWidth: true
        visible: diagnosticLabel.text.length > 0
        wrapMode: Text.WordWrap
        text: {
            root.session.diagnosticsRevision;
            root.translationBridge.revision;
            if (root.fieldPath.length === 0)
                return "";
            const key = root.session.diagnosticKey(root.fieldPath);
            if (key.length === 0)
                return "";
            return root.tr(key, root.session.diagnosticArgs(root.fieldPath));
        }
    }

    function currentValue() {
        switch (root.role) {
        case "constraintColumn":
            return root.session.constraintColumn(root.itemIndex);
        case "constraintInclude":
            return root.session.constraintInclude(root.itemIndex);
        case "referencedColumn":
            return root.session.referencedColumn(root.itemIndex);
        case "onDeleteSetColumn":
            return root.session.onDeleteSetColumn(root.itemIndex);
        case "indexInclude":
            return root.session.indexInclude(root.itemIndex);
        case "indexColumn":
            return root.session.indexColumnName(root.itemIndex);
        case "exclusionElement":
            return root.session.exclusionElementColumn(root.itemIndex);
        case "updateOfColumn":
            return root.session.updateOfColumn(root.itemIndex);
        case "matViewIndexColumn":
            return root.session.matViewIndexColumnName(root.parentIndex, root.itemIndex);
        case "matViewIndexInclude":
            return root.session.matViewIndexInclude(root.parentIndex, root.itemIndex);
        default:
            return root.session.selectedColumn;
        }
    }

    function writeToSession() {
        const value = columnCombo.editable && columnCombo.editText.length > 0 ? columnCombo.editText : columnCombo.currentText;
        switch (root.role) {
        case "constraintColumn":
            root.session.setConstraintColumn(root.itemIndex, value);
            break;
        case "constraintInclude":
            root.session.setConstraintInclude(root.itemIndex, value);
            break;
        case "referencedColumn":
            root.session.setReferencedColumn(root.itemIndex, value);
            break;
        case "onDeleteSetColumn":
            root.session.setOnDeleteSetColumn(root.itemIndex, value);
            break;
        case "indexInclude":
            root.session.setIndexInclude(root.itemIndex, value);
            break;
        case "indexColumn":
            root.session.setIndexColumnName(root.itemIndex, value);
            break;
        case "exclusionElement":
            root.session.setExclusionElementColumn(root.itemIndex, value);
            break;
        case "updateOfColumn":
            root.session.setUpdateOfColumn(root.itemIndex, value);
            break;
        case "matViewIndexColumn":
            root.session.setMatViewIndexColumnName(root.parentIndex, root.itemIndex, value);
            break;
        case "matViewIndexInclude":
            root.session.setMatViewIndexInclude(root.parentIndex, root.itemIndex, value);
            break;
        default:
            root.session.selectedColumn = value;
            break;
        }
    }

    function syncFromSession() {
        const index = columnCombo.find(root.currentValue());
        if (index >= 0)
            columnCombo.currentIndex = index;
        else if (columnCombo.editable)
            columnCombo.editText = root.currentValue();
    }
}
