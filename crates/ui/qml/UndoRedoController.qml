import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

// The Edit-menu Undo/Redo component (`specs/undo-history/tasks.md` task 6):
// a self-contained, non-visual unit bundling everything a future host --
// the workspace shell, landing with reverse-engineering (plan.md: "the
// Edit-menu Undo/Redo entries and Ctrl+Z / Ctrl+Shift+Z registered in the
// workspace shell ... enabled from bridge properties bound to
// can-undo/can-redo, labels from i18n keys; shortcut handling defers to any
// focused text-editing control") -- needs to mount both the Edit menu's two
// entries and their keyboard shortcuts from ONE object each: `undoAction`/
// `redoAction` are ordinary Qt Quick Controls `Action`s, so a host wires
// them into its own menu with `MenuItem { action: root.undoAction }` and
// gets the Ctrl+Z / Ctrl+Shift+Z shortcut for free -- `Action.shortcut`
// registers the same underlying Qt shortcut-context machinery a bare
// `Shortcut` item would, with no extra wiring on this component's own part.
// This crate never links `PgSchema.ConnectionManagement`'s consumer (the
// workspace shell does not exist yet, per the task's own scope line), so
// this file is not mounted anywhere in this feature's own tree -- it is
// registered in `crates/ui/build.rs`'s `QmlModule` like every other
// component here, ready for that later mount point.
//
// ## Enablement (acceptance criterion 5: "its menu entry and shortcut are
// disabled -- triggering them does nothing")
//
// `enabled` on both `Action`s binds straight to `bridge.canUndo`/`canRedo`
// (`crates/ui/src/undo_bridge.rs`'s `#[qproperty]`s). Qt Quick Controls' own
// contract for a disabled `Action` already guarantees neither a click on its
// bound `MenuItem` nor its `shortcut` firing `triggered`. `onTriggered`
// still re-checks `bridge.canUndo`/`canRedo` itself before calling
// `bridge.undo()`/`redo()` -- a one-line defensive guard, not a duplicate of
// Qt's own gate: it makes "disabled entries are inert" true by construction
// of this component's own code, independent of any Qt-internal
// enabled-vs-programmatic-trigger nuance this component does not need to
// take a position on. `crates/ui/tests/undo_redo_shortcuts_qml.rs` proves
// this through a real, synthetic Ctrl+Z key press against a fresh bridge
// (nothing to undo), not merely by trusting this comment.
//
// ## Focused-text-field deferral (acceptance criterion 6)
//
// Deliberately NOT implemented here as an explicit `Window.activeFocusItem`
// check. Qt Quick's own two-phase key dispatch already gives a focused,
// editable text control (`TextField`/`TextArea`, both `QQuickTextInput`-
// backed) first refusal over any `Action`/`Shortcut`-context match for a
// standard editing key sequence, via the `ShortcutOverride` event every such
// control accepts before Qt's shortcut map is ever consulted (Qt Quick
// `Keys`' own documented mechanism: "allows an item to intercept shortcut
// key presses ... only emitted for an item if that item has active focus").
// Reaching for our own `activeFocusItem` check here would not just be
// redundant, it would be actively wrong: this component's own `onTriggered`
// never even runs while a text field's own interception has claimed the
// key, so there is nothing left for a manual check to guard against -- the
// deferral is a property of using a plain `Action`, not of any code this
// component writes. Proven through the real engine (not merely asserted
// here) by the same `crates/ui/tests/undo_redo_shortcuts_qml.rs`, which
// injects a real synthetic Ctrl+Z / Ctrl+Shift+Z into a window with an
// actual, focused `TextField` and asserts the workspace bridge's state is
// untouched.
//
// Literal `"Ctrl+Z"` / `"Ctrl+Shift+Z"` sequences, not `StandardKey.Undo`/
// `StandardKey.Redo`: spec.md's acceptance criteria name these exact key
// combinations directly, and this project's own Wayland-only, Linux-only
// baseline (AGENTS.md) makes them unambiguous -- `StandardKey` resolution
// additionally depends on a platform theme's key-binding table, which the
// offscreen QPA platform this crate's own tests run under does not
// reliably provide, an avoidable source of test flakiness a literal
// sequence sidesteps entirely.
QtObject {
    id: root

    required property UndoHistoryBridge bridge
    required property TranslationBridge translationBridge
    property var editSession: null

    readonly property Action undoAction: Action {
        text: {
            root.translationBridge.revision;
            return root.translationBridge.tr("undo-menu-undo-label");
        }
        shortcut: "Ctrl+Z"
        enabled: {
            var locked = root.editSession && root.editSession.editingLocked;
            if (locked)
                return false;
            return root.bridge.canUndo || (root.editSession ? root.editSession.canUndo : false);
        }
        onTriggered: {
            if (root.editSession && root.editSession.editingLocked)
                return;
            if (root.editSession && root.editSession.canUndo) {
                root.editSession.undo();
            } else if (root.bridge.canUndo) {
                root.bridge.undo();
            }
        }
    }

    readonly property Action redoAction: Action {
        text: {
            root.translationBridge.revision;
            return root.translationBridge.tr("undo-menu-redo-label");
        }
        shortcut: "Ctrl+Shift+Z"
        enabled: {
            var locked = root.editSession && root.editSession.editingLocked;
            if (locked)
                return false;
            return root.bridge.canRedo || (root.editSession ? root.editSession.canRedo : false);
        }
        onTriggered: {
            if (root.editSession && root.editSession.editingLocked)
                return;
            if (root.editSession && root.editSession.canRedo) {
                root.editSession.redo();
            } else if (root.bridge.canRedo) {
                root.bridge.redo();
            }
        }
    }
}
