import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// The connection-definition editor form (spec: name, host, port, database,
// user, TLS options, plus the password, which never echoes a stored value —
// `passwordField` always starts blank, on both "new" and "edit" entry, and an
// empty value on save means "no password supplied"/"leave the stored secret
// untouched", exactly `DefinitionsModel::add`/`edit`'s own contract
// (`crates/ui/src/definitions_model.rs`).
//
// Validation boundary (docs/standards/QT-QML.md: "QML is a view layer only"):
// `nameValid`/`hostValid`/`databaseValid`/`userValid` below are
// presentational-only mirrors of the newtype rules `core`'s
// `ConnectionDefinitionError` already enforces (non-empty fields); the port
// range (1..=65535) needs no such mirror here — `portField`'s own
// `from`/`to` bounds already make an out-of-range value unreachable through
// this control, so there is no corresponding `portValid`/hint pair to keep
// in sync. They only drive the Save button's `enabled` state and the
// inline hint labels, so the user sees a problem before attempting a save.
// They never replace the bridge's own validation: every Save/Duplicate click
// still calls straight into `DefinitionsModel::add`/`edit`/`duplicate`, and
// the definitive accept/reject decision — including the duplicate-name
// rejection the spec calls out ("duplicate names are rejected with a
// message") — is whatever that call returns and, on rejection, the message
// it leaves in `lastError`. A form that (by some future bug) accepted fields
// this component's own checks wave through would still be rejected there,
// correctly, with the same message a user typing invalid input directly
// would see.
Pane {
    id: root

    required property DefinitionsModel definitionsModel
    // `null` selects "new definition" mode; otherwise the selected row's
    // snapshot forwarded by `ConnectionList.qml`'s `definitionSelected`
    // signal: `{ id, name, host, port, database, user, tlsMode }`.
    required property var editingRow

    readonly property bool isNew: root.editingRow === null
    readonly property bool nameValid: nameField.text.trim().length > 0
    readonly property bool hostValid: hostField.text.trim().length > 0
    readonly property bool databaseValid: databaseField.text.trim().length > 0
    readonly property bool userValid: userField.text.trim().length > 0
    readonly property bool formValid: root.nameValid && root.hostValid && root.databaseValid && root.userValid

    // Whether the most recent Save/Duplicate click warrants showing
    // `definitionsModel.lastError` — cleared whenever the fields reset so a
    // stale rejection never lingers over a freshly loaded or blanked form.
    property bool saveAttempted: false

    signal deleted

    function resetFields() {
        nameField.text = "";
        hostField.text = "";
        portField.value = 5432;
        databaseField.text = "";
        userField.text = "";
        passwordField.text = "";
        tlsCombo.currentIndex = 2;
        root.saveAttempted = false;
    }

    function loadFields(row) {
        nameField.text = row.name;
        hostField.text = row.host;
        portField.value = row.port;
        databaseField.text = row.database;
        userField.text = row.user;
        passwordField.text = "";
        tlsCombo.currentIndex = row.tlsMode;
        root.saveAttempted = false;
    }

    function save() {
        root.saveAttempted = true;
        if (root.isNew) {
            if (root.definitionsModel.add(nameField.text, hostField.text, portField.value, databaseField.text, userField.text, passwordField.text, tlsCombo.currentIndex)) {
                root.resetFields();
            }
        } else if (root.definitionsModel.edit(root.editingRow.id, nameField.text, hostField.text, portField.value, databaseField.text, userField.text, passwordField.text, tlsCombo.currentIndex)) {
            passwordField.text = "";
            root.saveAttempted = false;
        }
    }

    function remove() {
        if (root.definitionsModel.removeDefinition(root.editingRow.id)) {
            root.deleted();
        }
    }

    onEditingRowChanged: {
        if (root.editingRow === null) {
            root.resetFields();
        } else {
            root.loadFields(root.editingRow);
        }
    }
    Component.onCompleted: root.resetFields()

    ColumnLayout {
        anchors.fill: parent
        spacing: 8

        Label {
            text: root.isNew ? "New connection" : "Edit connection"
            font.bold: true
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 2

            Label {
                text: "Name"
            }
            TextField {
                id: nameField

                Layout.fillWidth: true
            }
            Label {
                visible: !root.nameValid
                text: "Name must not be empty."
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 2

            Label {
                text: "Host"
            }
            TextField {
                id: hostField

                Layout.fillWidth: true
            }
            Label {
                visible: !root.hostValid
                text: "Host must not be empty."
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 2

            Label {
                text: "Port"
            }
            SpinBox {
                id: portField

                Layout.fillWidth: true
                from: 1
                to: 65535
                editable: true
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 2

            Label {
                text: "Database"
            }
            TextField {
                id: databaseField

                Layout.fillWidth: true
            }
            Label {
                visible: !root.databaseValid
                text: "Database must not be empty."
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 2

            Label {
                text: "User"
            }
            TextField {
                id: userField

                Layout.fillWidth: true
            }
            Label {
                visible: !root.userValid
                text: "User must not be empty."
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 2

            Label {
                text: root.isNew ? "Password" : "Password (leave blank to keep the current one)"
            }
            TextField {
                id: passwordField

                Layout.fillWidth: true
                echoMode: TextInput.Password
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 2

            Label {
                text: "TLS mode"
            }
            ComboBox {
                id: tlsCombo

                Layout.fillWidth: true
                model: ["Disable", "Require", "Verify full"]
            }
        }

        Label {
            id: errorLabel

            Layout.fillWidth: true
            visible: root.saveAttempted && root.definitionsModel.lastError.length > 0
            text: root.definitionsModel.lastError
            wrapMode: Text.WordWrap
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 8

            Button {
                id: saveButton

                text: root.isNew ? "Add" : "Save"
                enabled: root.formValid

                onClicked: root.save()
            }

            Button {
                id: duplicateButton

                text: "Duplicate"
                enabled: !root.isNew

                onClicked: duplicateDialog.open()
            }

            Button {
                id: deleteButton

                text: "Delete"
                enabled: !root.isNew

                onClicked: root.remove()
            }
        }
    }

    DuplicateConnectionDialog {
        id: duplicateDialog

        onAccepted: {
            root.saveAttempted = true;
            root.definitionsModel.duplicate(root.editingRow.id, duplicateDialog.newName);
        }
    }
}
