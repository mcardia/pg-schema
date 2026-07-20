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
    required property TranslationBridge translationBridge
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

    // The selected TLS mode, tracked independently of `tlsCombo.currentIndex`
    // itself (i18n task 11's polish over the tlsCombo live-rebind gap this
    // file's own history recorded: "current_index is the only place the
    // selection lives ... reproducing the picker's pattern here would need
    // its own capture-and-restore step around the rebind"). `tlsCombo`'s own
    // `model` now rebinds on `revision` too (see below), which resets
    // `currentIndex` to `-1` the same way `SettingsDialog.qml`'s
    // `languageCombo` model rebind does — `onModelChanged` resyncs from this
    // property, and `resetFields`/`loadFields` write both this property and
    // `tlsCombo.currentIndex` together so the two never drift apart.
    property int tlsSelectedIndex: 2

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
    // Cascade F1 (i18n task 10 stage-3 synthesis, ratified both stages): a
    // catalog *key* plus its optional interpolation args, never
    // already-resolved text — `testResultLabel`'s own `text:` binding below
    // resolves it through `root.tr(...)`, which reads `revision` itself, so
    // this label re-renders correctly on a live language switch exactly
    // like every other migrated surface in this file. The previous shape
    // (`testResultText` caching `root.tr(...)`'s *return value* at signal
    // time) silently froze at whatever language was active the moment the
    // signal fired — never revisited afterward.
    property string testResultKey: ""
    property var testResultArgs: undefined
    // A standing notice about the live session: "already connected" on a
    // redundant Connect, or the unsolicited-disconnect message (spec: "a
    // connection dropped mid-session changes state to disconnected with a
    // notice") or a categorized connect failure. Cleared on a fresh
    // Connect click and on selecting a different row. Same key+args shape
    // and the same rationale as `testResultKey`/`testResultArgs` above.
    property string connectNoticeKey: ""
    property var connectNoticeArgs: undefined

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

    // A thin interpolation-aware wrapper (i18n task 6's "QML calling
    // convention" forward-obligation note, `crates/ui/src/i18n_bridge.rs`,
    // option 2): every call site in this file reads uniformly as
    // `root.tr(` plus a catalog key, with an optional second, interpolation
    // `args` object, dispatching to `translationBridge.tr`/`trWithArgs` as
    // needed, with the `revision` read centralized here instead of
    // repeated at every one of this form's many text bindings.
    function tr(key, args) {
        root.translationBridge.revision;
        return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
    }

    function resetFields() {
        nameField.text = "";
        hostField.text = "";
        portField.value = 5432;
        databaseField.text = "";
        userField.text = "";
        passwordField.text = "";
        root.tlsSelectedIndex = 2;
        tlsCombo.currentIndex = root.tlsSelectedIndex;
        root.saveAttempted = false;
    }

    function loadFields(row) {
        nameField.text = row.name;
        hostField.text = row.host;
        portField.value = row.port;
        databaseField.text = row.database;
        userField.text = row.user;
        passwordField.text = "";
        root.tlsSelectedIndex = row.tlsMode;
        tlsCombo.currentIndex = root.tlsSelectedIndex;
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
        root.testResultKey = "";
        root.testResultArgs = undefined;
        root.connectNoticeKey = "";
        root.connectNoticeArgs = undefined;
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
            // Stores the key + args, not resolved text (cascade F1) —
            // `testResultLabel`'s own `text:` binding resolves it.
            root.testResultKey = "connection-editor-test-succeeded";
            root.testResultArgs = {
                "serverVersion": serverVersion
            };
        }

        // `messageKey` is the i18n catalog key the error mapper already
        // resolved on the Rust side (`crate::i18n::error_mapping::
        // connection_failure_message_key`, i18n task 10) — no QML-side
        // category-to-text switch needed anymore; `testResultLabel`'s own
        // `text:` binding resolves it directly through `root.tr(...)`.
        function onTestFailed(id, messageKey, detail) {
            if (!root.isNew && id !== root.editingRow.id)
                return;

            root.testInProgress = false;
            root.testResultKind = "failure";
            root.testResultKey = messageKey;
            root.testResultArgs = undefined;
        }

        function onSessionConnected(id) {
            if (root.isNew || id !== root.editingRow.id)
                return;

            root.connectInProgress = false;
            root.sessionConnected = true;
            root.connectNoticeKey = "";
            root.connectNoticeArgs = undefined;
        }

        function onSessionConnectFailed(id, messageKey, detail) {
            if (root.isNew || id !== root.editingRow.id)
                return;

            root.connectInProgress = false;
            root.connectNoticeKey = messageKey;
            root.connectNoticeArgs = undefined;
        }

        function onSessionAlreadyConnected(id) {
            if (root.isNew || id !== root.editingRow.id)
                return;

            root.connectInProgress = false;
            root.sessionConnected = true;
            root.connectNoticeKey = "connection-editor-session-already-open";
            root.connectNoticeArgs = undefined;
        }

        function onSessionDisconnected(id, unsolicited) {
            if (root.isNew || id !== root.editingRow.id)
                return;

            root.sessionConnected = false;
            root.connectNoticeKey = unsolicited ? "connection-editor-session-dropped-notice" : "";
            root.connectNoticeArgs = undefined;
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
            text: root.isNew ? root.tr("connection-editor-title-new") : root.tr("connection-editor-title-edit")
            font.bold: true
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 2

            Label {
                text: root.tr("connection-editor-name-label")
            }
            TextField {
                id: nameField

                Layout.fillWidth: true
            }
            Label {
                visible: !root.nameValid
                text: root.tr("connection-editor-name-hint")
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 2

            Label {
                text: root.tr("connection-editor-host-label")
            }
            TextField {
                id: hostField

                Layout.fillWidth: true
            }
            Label {
                visible: !root.hostValid
                text: root.tr("connection-editor-host-hint")
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 2

            Label {
                text: root.tr("connection-editor-port-label")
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
                text: root.tr("connection-editor-database-label")
            }
            TextField {
                id: databaseField

                Layout.fillWidth: true
            }
            Label {
                visible: !root.databaseValid
                text: root.tr("connection-editor-database-hint")
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 2

            Label {
                text: root.tr("connection-editor-user-label")
            }
            TextField {
                id: userField

                Layout.fillWidth: true
            }
            Label {
                visible: !root.userValid
                text: root.tr("connection-editor-user-hint")
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 2

            Label {
                text: root.isNew ? root.tr("connection-editor-password-label-new") : root.tr("connection-editor-password-label-edit")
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
                text: root.tr("connection-editor-tls-label")
            }
            ComboBox {
                id: tlsCombo

                Layout.fillWidth: true
                // i18n task 11's fix for the gap this comment used to
                // record: `model` now rebinds on `revision` too, exactly
                // like `SettingsDialog.qml`'s own `languageCombo`. Unlike
                // that picker, TLS mode has no independent, rebind-proof
                // identifier to recover the selection from
                // (`currentIndex` — 0/1/2 — *is* the only place the
                // selection lives), so `root.tlsSelectedIndex` above is the
                // independent value this rebind needs: `onModelChanged`
                // resyncs `currentIndex` from it below, and `onActivated`
                // keeps it updated whenever the user picks a different
                // entry.
                model: {
                    root.translationBridge.revision;
                    return [root.translationBridge.tr("connection-editor-tls-option-disable"), root.translationBridge.tr("connection-editor-tls-option-require"), root.translationBridge.tr("connection-editor-tls-option-verify-full")];
                }
                onModelChanged: tlsCombo.currentIndex = root.tlsSelectedIndex
                onActivated: root.tlsSelectedIndex = tlsCombo.currentIndex
            }
        }

        Label {
            id: errorLabel

            Layout.fillWidth: true
            visible: root.saveAttempted && root.definitionsModel.lastError.length > 0
            // `definitionsModel.lastError` is a catalog *key* (or empty),
            // never already-resolved text (i18n task 10,
            // `crates/ui/src/definitions_model.rs`'s `mutation_error_key`)
            // — guarded so an empty key (no error) never becomes a
            // spurious "missing everywhere" lookup.
            text: root.definitionsModel.lastError.length > 0 ? root.tr(root.definitionsModel.lastError) : ""
            wrapMode: Text.WordWrap
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 8

            Button {
                id: saveButton

                text: root.isNew ? root.tr("connection-editor-add-button") : root.tr("connection-editor-save-button")
                enabled: root.formValid

                onClicked: root.save()
            }

            Button {
                id: duplicateButton

                text: root.tr("connection-editor-duplicate-button")
                enabled: !root.isNew

                onClicked: duplicateDialog.open()
            }

            Button {
                id: deleteButton

                text: root.tr("connection-editor-delete-button")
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

                text: root.tr("connection-editor-test-button")
                enabled: !root.testInProgress && root.formValid

                onClicked: {
                    root.testResultKind = "";
                    root.testResultKey = "";
                    root.testResultArgs = undefined;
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

                text: root.tr("connection-editor-cancel-test-button")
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

                text: root.tr("connection-editor-connect-button")
                visible: !root.sessionConnected
                enabled: !root.connectInProgress

                onClicked: {
                    root.connectNoticeKey = "";
                    root.connectNoticeArgs = undefined;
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

                text: root.tr("connection-editor-cancel-connect-button")
                visible: root.connectInProgress

                onClicked: {
                    root.connectionManagerBridge.cancelConnectSession();
                    root.connectInProgress = false;
                }
            }

            Button {
                id: disconnectButton

                text: root.tr("connection-editor-disconnect-button")
                visible: root.sessionConnected

                onClicked: root.connectionManagerBridge.disconnectSession(root.editingRow.id)
            }
        }

        Label {
            id: testResultLabel

            Layout.fillWidth: true
            // Not gated by `!root.isNew` (task 20): Test connection now
            // works on a brand-new, unsaved form too.
            visible: root.testResultKey.length > 0
            // Resolved declaratively from the key (+ optional args) `root`
            // stores — `root.tr` itself reads `revision`, so this binding
            // re-evaluates correctly on a live language switch (cascade F1).
            text: root.testResultKey.length > 0 ? root.tr(root.testResultKey, root.testResultArgs) : ""
            wrapMode: Text.WordWrap
        }

        Label {
            id: connectionStateLabel

            Layout.fillWidth: true
            visible: !root.isNew && root.sessionConnected
            text: root.tr("connection-editor-connected-label")
        }

        Label {
            id: connectNoticeLabel

            Layout.fillWidth: true
            visible: !root.isNew && root.connectNoticeKey.length > 0
            // Same declarative-resolution shape as `testResultLabel` above
            // (cascade F1).
            text: root.connectNoticeKey.length > 0 ? root.tr(root.connectNoticeKey, root.connectNoticeArgs) : ""
            wrapMode: Text.WordWrap
        }
    }

    DuplicateConnectionDialog {
        id: duplicateDialog

        translationBridge: root.translationBridge

        onAccepted: {
            root.saveAttempted = true;
            root.definitionsModel.duplicate(root.editingRow.id, duplicateDialog.newName);
            root.mutationAttempted();
        }
    }

    ConnectPasswordDialog {
        id: connectPasswordDialog

        translationBridge: root.translationBridge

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
