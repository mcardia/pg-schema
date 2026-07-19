import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

// The password prompt task 19's connect flow shows whenever
// `ConnectionManagerBridge::connectSession` reports `connectPasswordRequired`
// (`crates/ui/src/connection_manager.rs`): no password was typed and none is
// stored for the definition either (spec: "Connecting without a stored
// password prompts for it, with an option to save it to the keyring.").
//
// `ConnectionEditorForm.qml` reads `password`/`saveToKeyring` once `accepted`
// fires and re-calls `connectSession(id, password, true, saveToKeyring)` —
// `passwordConfirmed: true` is what tells the bridge this is the user's
// deliberate answer, so an explicitly blank `password` (Connect clicked with
// nothing typed) is honored as a passwordless attempt rather than
// re-triggering this same prompt (`ConnectionOpsState::connect`'s own doc,
// `crates/ui/src/view_model.rs`, has the full credential-resolution rule).
Dialog {
    id: root

    property alias password: passwordField.text
    property alias saveToKeyring: saveCheckBox.checked

    title: "Password required"
    modal: true
    standardButtons: Dialog.Ok | Dialog.Cancel

    onOpened: {
        passwordField.text = "";
        saveCheckBox.checked = false;
        passwordField.forceActiveFocus();
    }

    contentItem: ColumnLayout {
        spacing: 8

        Label {
            Layout.fillWidth: true
            text: "No stored password was found for this connection. Enter one to continue."
            wrapMode: Text.WordWrap
        }

        TextField {
            id: passwordField

            Layout.fillWidth: true
            echoMode: TextInput.Password
            placeholderText: "Password"
        }

        CheckBox {
            id: saveCheckBox

            text: "Save this password to the keyring"
        }
    }
}
