pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// One domain CHECK constraint (specs/model-editing/tasks.md task 21).
ColumnLayout {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session
    required property int checkIndex

    readonly property string namePath: "checkConstraints[" + root.checkIndex + "].name"
    readonly property string expressionPath: "checkConstraints[" + root.checkIndex + "].expression"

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
            return root.session.domainCheckName(root.checkIndex);
        }
        onTextEdited: root.session.setDomainCheckName(root.checkIndex, nameField.text)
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
            return root.tr("edit-field-check-expression-label");
        }
    }

    TextField {
        id: expressionField

        Layout.fillWidth: true
        text: {
            root.session.columnsRevision;
            return root.session.domainCheckExpression(root.checkIndex);
        }
        onTextEdited: root.session.setDomainCheckExpression(root.checkIndex, expressionField.text)
    }

    Label {
        id: expressionDiagnostic

        Layout.fillWidth: true
        visible: expressionDiagnostic.text.length > 0
        wrapMode: Text.WordWrap
        text: {
            root.session.diagnosticsRevision;
            root.translationBridge.revision;
            const key = root.session.diagnosticKey(root.expressionPath);
            if (key.length === 0)
                return "";
            return root.tr(key, root.session.diagnosticArgs(root.expressionPath));
        }
    }

    CheckBox {
        id: notValidBox

        checked: {
            root.session.columnsRevision;
            return root.session.domainCheckNotValid(root.checkIndex);
        }
        text: {
            root.translationBridge.revision;
            return root.tr("edit-field-not-valid-label");
        }
        onToggled: root.session.setDomainCheckNotValid(root.checkIndex, notValidBox.checked)
    }
}
