import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

// The Connections dialog (`specs/reverse-engineering/tasks.md` task 20):
// re-hosts `ConnectionManager.qml` (`specs/connection-management/tasks.md`
// task 18) behind the Database menu's "Connections…" entry. Until this
// feature landed, `ConnectionManager` was `main.qml`'s only content, mounted
// inline (spec.md's own "Until this feature lands ... this feature
// re-hosts it as the Connections dialog behind the Database menu" line) —
// this file is that re-host: a thin `Dialog` wrapper with no
// connection-editing logic of its own; every bridge/model still flows
// straight through to `ConnectionManager`, unchanged.
//
// `width`/`height` are set explicitly (not left to implicit content sizing)
// for the same reason `main.qml`'s own `ApplicationWindow` already hardcodes
// `width: 1024; height: 720` — `ConnectionManager`'s own two-pane layout
// (`ConnectionList` at a fixed `Layout.preferredWidth` plus a fill-width
// editor) needs a bounding size to resolve against; this is surface sizing,
// not the "fixed pixel positioning of dialog content" QT-QML.md's Layouts
// rule forbids (`ConnectionManager.qml` itself already arranges its own
// content with `RowLayout`/`ColumnLayout`, never anchors/pixel offsets).
//
// ## Lazy content: `Loader { active: root.visible }`
//
// `ConnectionManager.qml`'s own `Component.onCompleted`
// (`root.definitionsModel.takeRecoveryWarning()`) and its
// `secretStorePersistent` property initializer
// (`definitionsModel.isSecretStorePersistent()`) both require a *configured*
// `DefinitionsModel`/`ConnectionManagerBridge`
// (`crates/ui/src/definitions_model.rs`'s own "Configuring before use" —
// calling either invokable before `configure()` panics by design, via
// `DefinitionsModel::state()`'s own `.expect(...)`). Every real consumer of
// this dialog (the composition root, `crates/app/src/main.rs`) always
// configures both before `main.qml` ever loads, so eager content would be
// safe there either way — but a `Dialog`'s content is otherwise constructed
// immediately at document-load time, not deferred until first opened
// (`Popup` has no built-in lazy instantiation), which would force *every*
// future caller that merely loads `main.qml` — including its own shell
// structural tests, which have no other reason to need connection-management
// ports wired at all — to also construct real (or fake) `SecretStore`/
// `DefinitionStore`/`DbGateway` instances. Loading `ConnectionManager` only
// once this dialog is actually opened is a standing improvement independent
// of that (a dialog's content need not exist before the user ever opens it),
// not merely a test convenience.
Dialog {
    id: root

    required property DefinitionsModel definitionsModel
    required property ConnectionManagerBridge connectionManagerBridge
    required property TranslationBridge translationBridge

    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr("workspace-connections-dialog-title");
    }
    modal: true
    standardButtons: Dialog.Close
    width: 900
    height: 640

    // `root.definitionsModel`/`root.connectionManagerBridge`/
    // `root.translationBridge` referenced from inside this inline
    // `sourceComponent` value is the same well-established QML idiom every
    // `ListView`/`Repeater` delegate already relies on (an outer document's
    // `id` stays visible inside an implicitly-wrapped `Component` value) --
    // `qmllint` flags these three lines as `[unqualified]` regardless, a
    // known false positive stemming from the same root cause as every other
    // warning this file and `main.qml` produce under a bare `qmllint`
    // invocation with no import path to the build-generated
    // `PgSchema.ConnectionManagement` module (`scripts/hooks/pre-push`'s own
    // invocation matches this exactly, and accepts warnings-only output);
    // the tool cannot resolve `root`'s own declared property types across
    // that same unresolved import, which is what pushes this particular
    // case from its usual `[unresolved-type]` category into `[unqualified]`
    // instead. Reviewed, not a defect — the same property-forwarding shape
    // (`propertyName: root.propertyName`) is asserted, unflagged, everywhere
    // else this file and `main.qml` use it *outside* a `Component` value.
    Loader {
        anchors.fill: parent
        active: root.visible

        sourceComponent: ConnectionManager {
            definitionsModel: root.definitionsModel
            connectionManagerBridge: root.connectionManagerBridge
            translationBridge: root.translationBridge
        }
    }
}
