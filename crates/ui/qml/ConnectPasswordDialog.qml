import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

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

    required property TranslationBridge translationBridge

    property alias password: passwordField.text
    property alias saveToKeyring: saveCheckBox.checked

    // A thin interpolation-agnostic wrapper (i18n task 6's "QML calling
    // convention" forward-obligation note, `crates/ui/src/i18n_bridge.rs`):
    // every call site here reads uniformly as `root.tr(` plus a catalog
    // key, and the explicit `revision` read is centralized here rather
    // than repeated at each of this dialog's four text bindings.
    function tr(key) {
        root.translationBridge.revision;
        return root.translationBridge.tr(key);
    }

    title: root.tr("connection-password-dialog-title")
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
            text: root.tr("connection-password-dialog-message")
            wrapMode: Text.WordWrap
        }

        TextField {
            id: passwordField

            Layout.fillWidth: true
            echoMode: TextInput.Password
            placeholderText: root.tr("connection-password-dialog-placeholder")
        }

        CheckBox {
            id: saveCheckBox

            text: root.tr("connection-password-dialog-save-checkbox")
        }
    }
}
