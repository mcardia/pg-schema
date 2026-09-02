pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Nested materialized-view index (specs/model-editing/tasks.md task 20).
// All Index fields are editable here; confirm still owns validation.
ColumnLayout {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session
    required property int indexIndex

    readonly property string namePath: "indexes[" + root.indexIndex + "].name"
    readonly property string methodPath: "indexes[" + root.indexIndex + "].method"
    readonly property var columnIndices: {
        root.session.columnsRevision;
        const n = root.session.matViewIndexColumnCount(root.indexIndex);
        const out = [];
        for (let i = 0; i < n; i++)
            out.push(i);
        return out;
    }
    readonly property var includeIndices: {
        root.session.columnsRevision;
        const n = root.session.matViewIndexIncludeCount(root.indexIndex);
        const out = [];
        for (let i = 0; i < n; i++)
            out.push(i);
        return out;
    }

    spacing: 8

    function tr(key, args) {
        root.translationBridge.revision;
        return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
    }

    Label {
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-name-label");
        }
    }

    TextField {
        id: nameField

        Layout.fillWidth: true
        text: {
            root.session.columnsRevision;
            return root.session.matViewIndexName(root.indexIndex);
        }
        onTextEdited: root.session.setMatViewIndexName(root.indexIndex, nameField.text)
    }

    Label {
        id: nameDiagnostic

        Layout.fillWidth: true
        visible: nameDiagnostic.text.length > 0
        wrapMode: Text.WordWrap
        text: {
            root.session.diagnosticsRevision;
            root.translationBridge.revision;
            const key = root.session.diagnosticKey(root.namePath);
            if (key.length === 0)
                return "";
            return root.tr(key, root.session.diagnosticArgs(root.namePath));
        }
    }

    CheckBox {
        id: uniqueBox

        checked: {
            root.session.columnsRevision;
            return root.session.matViewIndexUnique(root.indexIndex);
        }
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-index-unique-label");
        }
        onToggled: root.session.setMatViewIndexUnique(root.indexIndex, uniqueBox.checked)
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
        text: {
            root.session.columnsRevision;
            return root.session.matViewIndexMethod(root.indexIndex);
        }
        onTextEdited: root.session.setMatViewIndexMethod(root.indexIndex, methodField.text)
    }

    Label {
        id: methodDiagnostic

        Layout.fillWidth: true
        visible: methodDiagnostic.text.length > 0
        wrapMode: Text.WordWrap
        text: {
            root.session.diagnosticsRevision;
            root.translationBridge.revision;
            const key = root.session.diagnosticKey(root.methodPath);
            if (key.length === 0)
                return "";
            return root.tr(key, root.session.diagnosticArgs(root.methodPath));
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
            matViewIndex: root.indexIndex
        }
    }

    RowLayout {
        Button {
            text: {
                root.translationBridge.revision;
                return root.tr("edit-index-add-column");
            }
            onClicked: root.session.addMatViewIndexColumn(root.indexIndex)
        }

        Button {
            enabled: {
                root.session.columnsRevision;
                return root.session.matViewIndexColumnCount(root.indexIndex) > 0;
            }
            text: {
                root.translationBridge.revision;
                return root.tr("edit-index-remove-column");
            }
            onClicked: root.session.removeMatViewIndexColumn(root.indexIndex, root.session.matViewIndexColumnCount(root.indexIndex) - 1)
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
            parentIndex: root.indexIndex
            role: "matViewIndexInclude"
            fieldPath: "indexes[" + root.indexIndex + "].include[" + modelData + "]"
        }
    }

    RowLayout {
        Button {
            text: {
                root.translationBridge.revision;
                return root.tr("edit-index-add-include");
            }
            onClicked: root.session.addMatViewIndexInclude(root.indexIndex)
        }

        Button {
            enabled: {
                root.session.columnsRevision;
                return root.session.matViewIndexIncludeCount(root.indexIndex) > 0;
            }
            text: {
                root.translationBridge.revision;
                return root.tr("edit-index-remove-include");
            }
            onClicked: root.session.removeMatViewIndexInclude(root.indexIndex, root.session.matViewIndexIncludeCount(root.indexIndex) - 1)
        }
    }

    CheckBox {
        id: nullsNotDistinctBox

        checked: {
            root.session.columnsRevision;
            return root.session.matViewIndexNullsNotDistinct(root.indexIndex);
        }
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-nulls-not-distinct-label");
        }
        onToggled: root.session.setMatViewIndexNullsNotDistinct(root.indexIndex, nullsNotDistinctBox.checked)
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
        text: {
            root.session.columnsRevision;
            return root.session.matViewIndexPredicate(root.indexIndex);
        }
        onTextEdited: root.session.setMatViewIndexPredicate(root.indexIndex, predicateField.text)
    }
}
