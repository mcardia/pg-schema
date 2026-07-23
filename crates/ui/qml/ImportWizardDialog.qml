import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

// The import wizard dialog (`specs/reverse-engineering/tasks.md` task 21):
// re-hosts `ImportWizard.qml` behind the Database menu's "Import…" entry
// and the pre-import empty state's "Import a database" button — the exact
// same `Dialog` + lazy `Loader { active: root.visible }` structural
// precedent `ConnectionsDialog.qml` already established (that file's own
// module doc has the full "why a `Loader`" rationale, including the
// lazy-Loader-vs-testability tension and its operator-ordered fix,
// `crates/ui/tests/workspace_recovery_warning_qml.rs` — both apply here
// unchanged): every real consumer (`crates/app`'s composition root) always
// configures `definitionsModel`/`connectionManagerBridge`/`importWizardBridge`
// before `main.qml` ever loads, but eager content would still force every
// future caller that merely loads `main.qml` — including its own shell
// structural tests — to construct real (or fake) `Introspector`/session
// ports it has no other reason to need.
//
// No `standardButtons` set here, deliberately — see `ImportWizard.qml`'s
// own module doc, "Every step is closable, and closing never bypasses
// cancellation," for why: `ImportWizard.qml`'s own per-step buttons are the
// wizard's only closing affordance, so cancellation is always attempted
// first.
Dialog {
    id: root

    required property DefinitionsModel definitionsModel
    required property ConnectionManagerBridge connectionManagerBridge
    required property ImportWizardBridge importWizardBridge
    required property TranslationBridge translationBridge

    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr("workspace-import-dialog-title");
    }
    modal: true
    width: 720
    height: 560

    // See `ConnectionsDialog.qml`'s own identical comment for why these
    // property-forwarding lines (and, here, the two `root.close()`/
    // `root.connectionsDialogRequested()` signal-handler bodies below,
    // which reference the same outer `root` id) are asserted, unflagged,
    // everywhere outside a `Component` value — `qmllint`'s `[unqualified]`
    // warning on this particular inline `sourceComponent` value is a known,
    // reviewed false positive stemming from the same unresolved-import root
    // cause that file documents in full.
    Loader {
        anchors.fill: parent
        active: root.visible

        sourceComponent: ImportWizard {
            definitionsModel: root.definitionsModel
            connectionManagerBridge: root.connectionManagerBridge
            importWizardBridge: root.importWizardBridge
            translationBridge: root.translationBridge

            onCloseRequested: root.close()
            onOpenConnectionsRequested: {
                root.close();
                root.connectionsDialogRequested();
            }
        }
    }

    // `ImportWizard.qml`'s own "open Connections" affordance (step 0, when
    // no saved connection has any live session yet) cannot reach
    // `main.qml`'s own `connectionsDialog` instance directly — this dialog
    // has no reference to a sibling dialog, by design, the same way
    // `ConnectionsDialog.qml` itself never reaches back into `main.qml`
    // either. Re-emitted here as this dialog's own signal instead, so
    // `main.qml` (the one document that mounts both dialogs) can wire it to
    // the real `connectionsDialog.open()` — one level of indirection,
    // rather than threading a second dialog reference down into
    // `ImportWizard.qml` itself.
    signal connectionsDialogRequested
}
