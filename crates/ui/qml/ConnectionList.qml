pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// The saved-definitions list (spec: "the list shows all saved definitions").
// Presentational only: every row's fields come straight from `definitionsModel`
// roles (`crates/ui/src/definitions_model.rs`'s `role_names`); this component
// makes no CRUD decision of its own, it only reports the user's intent
// (selecting a row, wanting a new one) upward via signals. `ConnectionManager.qml`
// owns turning those signals into the `editingRow` state the editor form reads.
ColumnLayout {
    id: root

    required property DefinitionsModel definitionsModel
    required property TranslationBridge translationBridge
    // `double`, not `int`: `DefinitionId` is a Rust `u64`/`i64` at the
    // bridge boundary (`DefinitionsModel::data`'s `role::ID` arm returns
    // `row.id.value() as i64`); QML's `int` is only 32 bits and would
    // silently truncate any id past `i32::MAX`. `double` (a JS/QML Number)
    // carries the full value exactly up to 2^53, comfortably past any id
    // this app will ever mint.
    required property double selectedId

    signal definitionSelected(double id, string name, string host, int port, string database, string user, int tlsMode)
    signal newRequested

    spacing: 6

    Button {
        id: newButton

        Layout.fillWidth: true
        text: {
            root.translationBridge.revision;
            return root.translationBridge.tr("connection-list-new-button");
        }

        onClicked: root.newRequested()
    }

    ListView {
        id: listView

        Layout.fillWidth: true
        Layout.fillHeight: true
        clip: true
        model: root.definitionsModel

        ScrollBar.vertical: ScrollBar {}

        delegate: ItemDelegate {
            id: delegateRoot

            // A required property named `id` triggers a `qmlformat` 6.11
            // crash (silent exit 1, no diagnostic) — reproduced in isolation
            // against a minimal `ItemDelegate`; `id` is otherwise a perfectly
            // valid role-matching required-property name per Qt's own
            // delegate-role documentation, so this is a tooling limitation,
            // not a QML defect. `required property var model` is qmllint's
            // own suggested alternative (its "implicitly injected" hint) and
            // sidesteps the crash entirely: every role, including `id`, is
            // read off `delegateRoot.model` instead of its own
            // same-named required property.
            required property int index
            required property var model

            width: listView.width
            highlighted: delegateRoot.model.id === root.selectedId
            text: delegateRoot.model.name + " — " + delegateRoot.model.host + ":" + delegateRoot.model.port

            onClicked: root.definitionSelected(delegateRoot.model.id, delegateRoot.model.name, delegateRoot.model.host, delegateRoot.model.port, delegateRoot.model.database, delegateRoot.model.user, delegateRoot.model.tlsMode)
        }
    }
}
