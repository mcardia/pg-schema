import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// One function / procedure argument (specs/model-editing/tasks.md task 20).
// Name is optional; an empty field is an unnamed positional argument.
ColumnLayout {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session
    required property int argumentIndex

    readonly property string namePath: "arguments[" + root.argumentIndex + "].name"
    readonly property string dataTypePath: "arguments[" + root.argumentIndex + "].dataType"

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
            return root.session.argumentName(root.argumentIndex);
        }
        onTextEdited: root.session.setArgumentName(root.argumentIndex, nameField.text)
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

    Label {
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-data-type-label");
        }
    }

    ComboBox {
        id: typeCombo

        Layout.fillWidth: true
        editable: true
        model: root.session.dataTypes
        onActivated: root.writeDataType()
        onAccepted: root.writeDataType()

        Component.onCompleted: root.syncDataType()

        Connections {
            function onDataTypesChanged() {
                root.syncDataType();
            }
            function onColumnsRevisionChanged() {
                root.syncDataType();
            }

            target: root.session
        }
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
            return root.tr("edit-field-argument-mode-label");
        }
    }

    ComboBox {
        id: modeCombo

        Layout.fillWidth: true
        textRole: "label"
        valueRole: "value"
        model: {
            root.translationBridge.revision;
            return [
                {
                    "value": "in",
                    "label": root.tr("edit-argument-mode-in")
                },
                {
                    "value": "out",
                    "label": root.tr("edit-argument-mode-out")
                },
                {
                    "value": "inout",
                    "label": root.tr("edit-argument-mode-inout")
                },
                {
                    "value": "variadic",
                    "label": root.tr("edit-argument-mode-variadic")
                },
                {
                    "value": "table",
                    "label": root.tr("edit-argument-mode-table")
                }
            ];
        }
        onActivated: root.session.setArgumentMode(root.argumentIndex, modeCombo.currentValue)

        Component.onCompleted: root.syncMode()

        Connections {
            function onColumnsRevisionChanged() {
                root.syncMode();
            }

            target: root.session
        }
    }

    Label {
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-argument-default-label");
        }
    }

    TextField {
        id: defaultField

        Layout.fillWidth: true
        text: {
            root.session.columnsRevision;
            return root.session.argumentDefaultExpression(root.argumentIndex);
        }
        onTextEdited: root.session.setArgumentDefaultExpression(root.argumentIndex, defaultField.text)
    }

    function currentDataType() {
        root.session.columnsRevision;
        return root.session.argumentDataType(root.argumentIndex);
    }

    function writeDataType() {
        const value = typeCombo.editText.length > 0 ? typeCombo.editText : typeCombo.currentText;
        root.session.setArgumentDataType(root.argumentIndex, value);
    }

    function syncDataType() {
        const index = typeCombo.find(root.currentDataType());
        if (index >= 0)
            typeCombo.currentIndex = index;
        else
            typeCombo.editText = root.currentDataType();
    }

    function syncMode() {
        modeCombo.currentIndex = modeCombo.indexOfValue(root.session.argumentMode(root.argumentIndex));
    }
}
