pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// The connection-manager surface (`specs/connection-management/tasks.md`
// task 18): the saved-definitions list plus the editor form, wired to
// `DefinitionsModel` (`crates/ui/src/definitions_model.rs`). Test-connection,
// connect/disconnect, and the keyring-degradation notice are
// `ConnectionManagerBridge`'s surface — task 19, deliberately absent here.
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

    // Snapshot only — never refreshed after a successful edit. `.id` stays
    // valid (edit cannot change a definition's id), but `.name`/`.host`/
    // `.port`/`.database`/`.user`/`.tlsMode` keep reading whatever
    // `ConnectionList.qml` last reported at selection time, not what
    // `ConnectionEditorForm.qml`'s `save()` just persisted through
    // `DefinitionsModel::edit`. Harmless today: nothing here reads those
    // fields back out of `editingRow` after a save, only the form's own
    // controls do. Any future consumer of this property (tasks 19/20) that
    // needs a field other than `.id` after an edit must re-fetch the row
    // from `definitionsModel` first — do not assume this snapshot is fresh.
    property var editingRow: null

    RowLayout {
        anchors.fill: parent
        spacing: 12

        ConnectionList {
            id: connectionList

            Layout.preferredWidth: 260
            Layout.fillHeight: true
            definitionsModel: root.definitionsModel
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
            editingRow: root.editingRow

            onDeleted: root.editingRow = null
        }
    }
}
