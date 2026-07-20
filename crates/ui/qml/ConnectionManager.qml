pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// The connection-manager surface (`specs/connection-management/tasks.md`
// task 18): the saved-definitions list plus the editor form, wired to
// `DefinitionsModel` (`crates/ui/src/definitions_model.rs`). Test-connection,
// connect/disconnect, and the keyring-degradation notice (task 19) ride
// `ConnectionManagerBridge` (`crates/ui/src/connection_manager.rs`) and this
// component's own `isSecretStorePersistent` banner, respectively.
//
// `editingRow` is the only state this component owns: `null` for "add a new
// definition", otherwise the snapshot of whichever row `ConnectionList.qml`'s
// `definitionSelected` signal last reported. Forwarding that snapshot
// (rather than looking a row up by id through the model) keeps every
// component here a plain, presentational consumer of whatever the bridge
// already exposes — the role names `DefinitionsModel::role_names` declares —
// with no invented data-access path of its own.
Pane {
    id: root

    required property DefinitionsModel definitionsModel
    required property ConnectionManagerBridge connectionManagerBridge
    required property TranslationBridge translationBridge

    // Snapshot only — never refreshed after a successful edit. `.id` stays
    // valid (edit cannot change a definition's id), but `.name`/`.host`/
    // `.port`/`.database`/`.user`/`.tlsMode` keep reading whatever
    // `ConnectionList.qml` last reported at selection time, not what
    // `ConnectionEditorForm.qml`'s `save()` just persisted through
    // `DefinitionsModel::edit`. Harmless today: nothing here reads those
    // fields back out of `editingRow` after a save, only the form's own
    // controls do. `ConnectionEditorForm.qml` (task 19) additionally relies
    // on `.id` staying valid across a row switch to re-sync its own
    // connection-state and cancel any in-flight attempt for the previously
    // selected row.
    property var editingRow: null

    // The ADR-004 degradation notice (spec: "Given no keyring daemon
    // available, when the user saves a connection... the UI states why
    // persistence is off"). `DefinitionsModel::isSecretStorePersistent` is
    // a plain invokable, not a `#[qproperty]` — nothing on the Rust side
    // pushes a change notification for it, so this cannot be a live
    // binding; a plain one-shot binding would only ever reflect
    // availability at component-completion time, decoupled from the "when
    // the user saves" trigger the criterion actually names. Re-checked
    // instead on `ConnectionEditorForm.qml`'s own `mutationAttempted`
    // signal — every add/edit/duplicate/delete and every prompted
    // save-to-keyring attempt, exactly the moments availability could
    // plausibly have just been exercised or changed (cascade review, task
    // 19, finding 5 / missed item 1) — not a polling timer QT-QML.md
    // forbids, just a re-read at the specific events that matter.
    property bool secretStorePersistent: definitionsModel.isSecretStorePersistent()

    // The config-file recovery notice (spec.md's connection-definition-
    // persistence exception: "a corrupt definitions file starts the app
    // with an empty list plus a warning"; docs/reference/app-config.md's
    // shared corrupt-file-recovery rule). `DefinitionsModel::load` (called
    // once by the composition root, task 20, before this component is ever
    // instantiated) is the only moment a recovery can happen, so reading
    // `takeRecoveryWarning` once here — not a poll — is enough to catch it.
    property string configRecoveryWarning: ""

    Component.onCompleted: root.configRecoveryWarning = root.definitionsModel.takeRecoveryWarning()

    ColumnLayout {
        anchors.fill: parent
        spacing: 8

        // Deliberately not routed through a catalog key yet.
        // `configRecoveryWarning` is a pre-rendered diagnostic string built
        // in `adapter-config` (`JsonDefinitionStore::recover_from_corrupt_file`):
        // the underlying parse/IO error's own `Display` text plus the
        // backup file path, concatenated in Rust before this property ever
        // sees it. Interpolating it wholesale into a catalog entry via a
        // `{ $reason }` placeholder would embed that English adapter prose
        // inside an otherwise-localized message frame — the same shape
        // `testFailed`/`sessionConnectFailed`'s own `detail` argument
        // deliberately avoids by staying log-only and never reaching a
        // label. The candidate fix is a frame-only key (a translated
        // sentence introducing the warning, with the diagnostic detail
        // itself left in the adapter's own WARN log rather than shown
        // verbatim). Task 11's own decision: deferred, not implemented —
        // the fix needs a new `DefinitionsModelState`/`DefinitionsModel`
        // API shape (the frame/detail split has to happen before
        // `take_recovery_warning` hands a string to QML at all), which is
        // orthogonal to task 11's own deliverables (resources, the
        // OS-level locale-change trigger, QML smoke tests); left for an
        // explicit operator decision or a later task. Explicitly
        // allowlisted, with this same rationale, in
        // `crates/ui/tests/i18n_no_literal_strings_lint.rs`.
        Label {
            id: configRecoveryNotice

            Layout.fillWidth: true
            visible: root.configRecoveryWarning.length > 0
            text: root.configRecoveryWarning
            wrapMode: Text.WordWrap
        }

        Label {
            id: keyringDegradationNotice

            Layout.fillWidth: true
            visible: !root.secretStorePersistent
            text: {
                root.translationBridge.revision;
                return root.translationBridge.tr("connection-keyring-degraded-notice");
            }
            wrapMode: Text.WordWrap
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 12

            ConnectionList {
                id: connectionList

                Layout.preferredWidth: 260
                Layout.fillHeight: true
                definitionsModel: root.definitionsModel
                translationBridge: root.translationBridge
                selectedId: root.editingRow ? root.editingRow.id : -1

                onDefinitionSelected: (id, name, host, port, database, user, tlsMode) => {
                    root.editingRow = {
                        "id": id,
                        "name": name,
                        "host": host,
                        "port": port,
                        "database": database,
                        "user": user,
                        "tlsMode": tlsMode
                    };
                }
                onNewRequested: root.editingRow = null
            }

            ConnectionEditorForm {
                id: editorForm

                Layout.fillWidth: true
                Layout.fillHeight: true
                definitionsModel: root.definitionsModel
                connectionManagerBridge: root.connectionManagerBridge
                translationBridge: root.translationBridge
                editingRow: root.editingRow

                onDeleted: root.editingRow = null
                onMutationAttempted: root.secretStorePersistent = root.definitionsModel.isSecretStorePersistent()
            }
        }
    }
}
