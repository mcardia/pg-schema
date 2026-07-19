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
    // The sibling test-connection/connect/disconnect controller (task 19,
    // `crates/ui/src/connection_manager.rs`) — a distinct bridge object from
    // `definitionsModel`, sharing only the same underlying collection on the
    // Rust side (`crate::view_model`'s own module doc).
    required property ConnectionManagerBridge connectionManagerBridge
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

    // --- Test-connection / connect / disconnect state (task 19) -----------
    //
    // None of this is validation or a connection decision of its own — it
    // only mirrors what `ConnectionManagerBridge`'s signals already reported,
    // so QML stays a declarative view over Rust-owned state per
    // docs/standards/QT-QML.md. `editingRow.id` is the only field this
    // component reads back out of that snapshot after the initial load (the
    // one field the snapshot comment guarantees stays valid, per
    // `ConnectionManager.qml`'s own note).
    property bool testInProgress: false
    property bool connectInProgress: false
    property bool sessionConnected: false
    // "" (nothing tested yet this selection) | "success" | "failure".
    property string testResultKind: ""
    property string testResultText: ""
    // A standing notice about the live session: "already connected" on a
    // redundant Connect, or the unsolicited-disconnect message (spec: "a
    // connection dropped mid-session changes state to disconnected with a
    // notice") or a categorized connect failure. Cleared on a fresh
    // Connect click and on selecting a different row.
    property string connectNotice: ""

    // The definition id `connectPasswordRequired` was actually raised for,
    // captured from the signal's own argument at the moment the prompt
    // opens — not re-derived from `root.editingRow.id` later, at Accept
    // time (cascade review, task 19, finding 4: re-deriving from mutable
    // state that could, in principle, have moved on by then is the fragile
    // pattern, even though `ConnectPasswordDialog`'s `modal: true` makes no
    // input path reachable to actually change `editingRow` while it is open
    // today — see `onEditingRowChanged` below for the accompanying
    // defense-in-depth). `-1` means "no prompt pending".
    property double pendingPasswordId: -1

    // Maps a `ConnectionFailure` category int (`crate::connection_manager::
    // failure_category`'s own 0..=3 mapping — NetworkUnreachable, AuthFailed,
    // TlsFailed, UnsupportedVersion, in that order) to an interim-English,
    // spec-worded message (QT-QML.md's connection-management exception).
    // Trivial label formatting only (QT-QML.md: "JavaScript in QML is
    // limited to trivial glue") — the categorization itself already happened
    // in Rust; this only chooses the matching text.
    function categoryMessage(category) {
        switch (category) {
        case 0:
            return "Network unreachable: could not reach the server.";
        case 1:
            return "Authentication failed: check the username and password.";
        case 2:
            return "TLS/certificate validation failed.";
        case 3:
            return "Server version is below PostgreSQL 14, which is not supported.";
        default:
            return "Connection attempt failed.";
        }
    }

    signal deleted
    // Raised after every CRUD or save-to-keyring attempt that could have
    // touched the secret store (add/edit/duplicate/delete, and a prompted
    // connect with "save to keyring" checked) — `ConnectionManager.qml`
    // re-reads `isSecretStorePersistent()` on this signal so the
    // keyring-degradation banner tracks a save-time trigger (spec.md: "when
    // the user saves a connection...the UI states why persistence is off")
    // instead of only the value read once at load (cascade review, task 19,
    // finding 5 / missed item 1). `isSecretStorePersistent` itself carries
    // no `NOTIFY`, so this is the cheap, non-polling substitute — re-check
    // only at the moments a save could plausibly have changed the answer.
    signal mutationAttempted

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
        root.mutationAttempted();
    }

    function remove() {
        if (root.definitionsModel.removeDefinition(root.editingRow.id)) {
            root.deleted();
        }
        root.mutationAttempted();
    }

    // Selecting a different row (or dropping back to "new") abandons
    // whatever test-connection/connect attempt was in flight for the
    // previous one — best-effort, per `cancelTestConnection`/
    // `cancelConnectSession`'s own contract (a late result may still
    // arrive, but the signal handlers below already ignore anything not
    // matching `root.editingRow.id` at the time it fires) — and re-syncs
    // the connected-state badge for whichever row is now selected via
    // `isConnected`, the one synchronous, point-in-time query this bridge
    // exposes (no polling: every subsequent update rides the bridge's own
    // signals, handled below). Also closes `connectPasswordDialog` and
    // clears `pendingPasswordId` — defense in depth alongside finding 4's
    // fix, in case a future composition ever adds a way to change
    // `editingRow` out from under an open, `modal: true` dialog that no
    // input path can reach today.
    onEditingRowChanged: {
        if (root.testInProgress) {
            root.connectionManagerBridge.cancelTestConnection();
        }
        if (root.connectInProgress) {
            root.connectionManagerBridge.cancelConnectSession();
        }
        root.testInProgress = false;
        root.connectInProgress = false;
        root.testResultKind = "";
        root.testResultText = "";
        root.connectNotice = "";
        connectPasswordDialog.close();
        root.pendingPasswordId = -1;
        if (root.editingRow === null) {
            root.resetFields();
            root.sessionConnected = false;
        } else {
            root.loadFields(root.editingRow);
            root.sessionConnected = root.connectionManagerBridge.isConnected(root.editingRow.id);
        }
    }
    Component.onCompleted: root.resetFields()

    Connections {
        target: root.connectionManagerBridge

        // `id` is `testConnectionWithValues`'s own `existing_id` argument
        // echoed back (`-1` for a brand-new, unsaved form) — unlike the
        // connect/disconnect signals below, it is only meaningful to match
        // against `root.editingRow.id` while editing an existing row; a new
        // row has no id to match against, so any result while one is in
        // flight is necessarily this form's own (the Rust-side per-attempt
        // token already drops anything superseded by a row switch or a
        // newer attempt — `crate::view_model::ConnectionOpsState`'s own
        // "Per-attempt result tokens" doc).
        function onTestSucceeded(id, serverVersion) {
            if (!root.isNew && id !== root.editingRow.id)
                return;

            root.testInProgress = false;
            root.testResultKind = "success";
            root.testResultText = "Connected successfully — server version " + serverVersion + ".";
        }

        function onTestFailed(id, category, detail) {
            if (!root.isNew && id !== root.editingRow.id)
                return;

            root.testInProgress = false;
            root.testResultKind = "failure";
            root.testResultText = root.categoryMessage(category);
        }

        function onSessionConnected(id) {
            if (root.isNew || id !== root.editingRow.id)
                return;

            root.connectInProgress = false;
            root.sessionConnected = true;
            root.connectNotice = "";
        }

        function onSessionConnectFailed(id, category, detail) {
            if (root.isNew || id !== root.editingRow.id)
                return;

            root.connectInProgress = false;
            root.connectNotice = root.categoryMessage(category);
        }

        function onSessionAlreadyConnected(id) {
            if (root.isNew || id !== root.editingRow.id)
                return;

            root.connectInProgress = false;
            root.sessionConnected = true;
            root.connectNotice = "A session for this connection is already open.";
        }

        function onSessionDisconnected(id, unsolicited) {
            if (root.isNew || id !== root.editingRow.id)
                return;

            root.sessionConnected = false;
            root.connectNotice = unsolicited ? "The connection was dropped unexpectedly." : "";
        }

        function onConnectPasswordRequired(id) {
            if (root.isNew || id !== root.editingRow.id)
                return;

            root.connectInProgress = false;
            // Captured here, from the signal's own argument — not
            // re-derived from `root.editingRow.id` later, at Accept time
            // (cascade review, task 19, finding 4).
            root.pendingPasswordId = id;
            connectPasswordDialog.open();
        }
    }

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
                // A port is an identifier, not a quantity: SpinBox's default
                // textFromValue applies the current locale's digit grouping
                // (e.g. "5,432"), which must never appear on a port number.
                textFromValue: function (value, locale) {
                    return value.toString();
                }
                valueFromText: function (text, locale) {
                    return parseInt(text, 10);
                }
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

        // Test-connection (task 20): works on the *current form values*,
        // saved or not — spec.md's Test connection FR names no
        // saved-definition precondition ("on demand, attempts a real
        // connection"). `enabled` reuses `root.formValid` as-is: that
        // property was never a uniqueness check (only `add`/`edit`'s own
        // collision check is, at save time) — it only requires the
        // newtype-backed fields to be individually valid, which is exactly
        // what `testConnectionWithValues` needs to build a definition to
        // test, so no separate "testValid" property is needed.
        RowLayout {
            Layout.fillWidth: true
            spacing: 8

            Button {
                id: testButton

                text: "Test connection"
                enabled: !root.testInProgress && root.formValid

                onClicked: {
                    root.testResultKind = "";
                    root.testResultText = "";
                    root.testInProgress = true;
                    // A synchronous `false` (an invalid field slipped past
                    // `formValid` somehow — nothing started) must not leave
                    // the button stuck disabled with no result ever
                    // arriving to reset it (cascade review, task 19, finding
                    // 8, applied identically here).
                    if (!root.connectionManagerBridge.testConnectionWithValues(nameField.text, hostField.text, portField.value, databaseField.text, userField.text, passwordField.text, tlsCombo.currentIndex, root.isNew ? -1 : root.editingRow.id)) {
                        root.testInProgress = false;
                    }
                }
            }

            Button {
                id: cancelTestButton

                text: "Cancel test"
                visible: root.testInProgress

                onClicked: {
                    root.connectionManagerBridge.cancelTestConnection();
                    root.testInProgress = false;
                }
            }
        }

        // Connect / disconnect (task 19). Only meaningful for an
        // already-saved definition: `ConnectionManagerBridge` resolves the
        // live session by the collection-assigned `id`
        // (`crate::view_model::ConnectionOpsState::definition_for`), which a
        // brand-new, unsaved definition does not have yet — save first.
        // Unlike Test connection above, this is not a spec-driven
        // constraint task 20 removes: the spec's connect/disconnect FR
        // itself opens a *live session from a definition*, which only ever
        // makes sense for one the user has actually saved.
        RowLayout {
            Layout.fillWidth: true
            spacing: 8
            visible: !root.isNew

            Button {
                id: connectButton

                text: "Connect"
                visible: !root.sessionConnected
                enabled: !root.connectInProgress

                onClicked: {
                    root.connectNotice = "";
                    root.connectInProgress = true;
                    // No password/confirmation/save yet: the plain Connect
                    // action always tries the stored secret first
                    // (`ConnectionOpsState::connect`'s own resolution rule);
                    // `connectPasswordRequired` opens the prompt below only
                    // if that resolution comes up empty (and already resets
                    // `connectInProgress` itself when it fires). A
                    // synchronous `false` for any other reason (the id no
                    // longer names a saved definition) must equally not
                    // leave the button stuck disabled (cascade review, task
                    // 19, finding 8).
                    if (!root.connectionManagerBridge.connectSession(root.editingRow.id, "", false, false)) {
                        root.connectInProgress = false;
                    }
                }
            }

            Button {
                id: cancelConnectButton

                text: "Cancel connect"
                visible: root.connectInProgress

                onClicked: {
                    root.connectionManagerBridge.cancelConnectSession();
                    root.connectInProgress = false;
                }
            }

            Button {
                id: disconnectButton

                text: "Disconnect"
                visible: root.sessionConnected

                onClicked: root.connectionManagerBridge.disconnectSession(root.editingRow.id)
            }
        }

        Label {
            id: testResultLabel

            Layout.fillWidth: true
            // Not gated by `!root.isNew` (task 20): Test connection now
            // works on a brand-new, unsaved form too.
            visible: root.testResultText.length > 0
            text: root.testResultText
            wrapMode: Text.WordWrap
        }

        Label {
            id: connectionStateLabel

            Layout.fillWidth: true
            visible: !root.isNew && root.sessionConnected
            text: "Connected."
        }

        Label {
            id: connectNoticeLabel

            Layout.fillWidth: true
            visible: !root.isNew && root.connectNotice.length > 0
            text: root.connectNotice
            wrapMode: Text.WordWrap
        }
    }

    DuplicateConnectionDialog {
        id: duplicateDialog

        onAccepted: {
            root.saveAttempted = true;
            root.definitionsModel.duplicate(root.editingRow.id, duplicateDialog.newName);
            root.mutationAttempted();
        }
    }

    ConnectPasswordDialog {
        id: connectPasswordDialog

        onAccepted: {
            // Defensive: `pendingPasswordId` is only ever set by
            // `onConnectPasswordRequired` right before opening this dialog,
            // and cleared (dialog closed alongside it) by
            // `onEditingRowChanged` — a negative value here means the
            // prompt is being accepted with nothing actually pending, which
            // should be unreachable, but this guard costs nothing and never
            // sends a bogus id to the bridge (cascade review, task 19,
            // finding 4).
            if (root.pendingPasswordId < 0)
                return;

            root.connectInProgress = true;
            root.connectionManagerBridge.connectSession(root.pendingPasswordId, connectPasswordDialog.password, true, connectPasswordDialog.saveToKeyring);
            root.pendingPasswordId = -1;
            root.mutationAttempted();
        }
    }
}
