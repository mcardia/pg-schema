import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// The application's root QML document — the workspace shell
// (`specs/reverse-engineering/tasks.md` task 20; spec.md's own "Workspace
// shell" FR): the one file `crates/app`'s `main()` loads via
// `QQmlApplicationEngine::load()`. Originally connection-management's own
// entry point (task 20 of `specs/connection-management/tasks.md`, hosting
// `ConnectionManager.qml` inline as its only content); this task re-hosts
// that surface behind the Database menu's "Connections…" entry
// (`ConnectionsDialog.qml`) and gives the window its menu bar, standard
// shortcuts, and pre-import empty state instead.
//
// `definitionsModel`/`connectionManagerBridge`/`translationBridge`/
// `undoHistoryBridge` are `required property` exactly as the components
// below declare them: the composition root constructs and `configure`s
// every `#[qml_element]` instance in Rust (they need the concrete
// `adapter-*` ports injected, which this crate never links — see `crate`'s
// own module doc), then supplies them here via
// `QQmlApplicationEngine::set_initial_properties` *before* `load()` runs
// (docs/standards/CXX-QT.md's "Application entry" recipe; Qt's own
// mechanism for satisfying a root component's required properties from
// outside QML). Lowercase file name, deliberately not PascalCase
// (docs/standards/QT-QML.md's naming convention names PascalCase for
// reusable *components*): this file is the application entry point, never
// imported by another `.qml` file, matching the upstream CXX-Qt
// getting-started example's own `main.qml` convention.
//
// `header`'s settings button (i18n task 9, `specs/i18n/tasks.md`) is
// preserved unchanged: this app's only entry point into
// `SettingsDialog.qml` — the settings dialog itself is created by that
// feature; theming later extends the same dialog with its own control, per
// that feature's own plan.md. It stays on the `header` `ToolBar`, outside
// the `menuBar` below: it is not one of the three menus spec.md names.
//
// ## Menu-by-menu, entry-by-entry: what exists at this point in
// AGENTS.md's execution order, and why
//
// spec.md's own "Exceptions" block: "A menu entry whose owning feature has
// not been executed yet simply does not exist — the shell never shows dead
// entries." Applied against AGENTS.md's numbered feature list, at this
// task's own position (reverse-engineering, position 4, task 20 of 24):
//
// - **Project**: `connection-management`/`i18n`/`undo-history` (positions
//   1-3) carry no Project-menu obligation of their own; `project-save-load`
//   (position 6: open, recent projects, save, save as, close project) has
//   not started. Per the acceptance criterion's own "standard shortcuts
//   active for the features present" wording, Ctrl+S/Ctrl+O belong to that
//   same unlanded feature and stay unwired along with their menu entries —
//   a shortcut and its menu entry are never decoupled here, exactly as a
//   disabled/absent *entry* would never fire a shortcut that outlived it.
//   **Quit** (Ctrl+Q) is the one Project-menu entry present: it belongs to
//   no feature-specific spec, `Qt.quit()` is meaningful the moment a window
//   exists, and spec.md lists Ctrl+Q alongside Ctrl+S/Ctrl+O as one of the
//   shell's own "standard shortcuts" without tying it to project-save-load's
//   own FR the way open/save/recents are.
// - **Edit**: `undo-history` (position 3) is complete and registers exactly
//   here — `UndoRedoController.qml`'s own module doc names this file's mount
//   point explicitly ("not yet mounted anywhere ... ready for that later
//   mount point"). Both `MenuItem`s bind `action: undoRedoController.undoAction`/
//   `redoAction` directly — the documented mount contract, which gets the
//   Ctrl+Z / Ctrl+Shift+Z shortcuts for free through `Action.shortcut`, no
//   separate wiring.
// - **Database**: `connection-management` (position 1) is complete, so
//   "Connections…" is present, opening `ConnectionsDialog.qml` — the
//   re-host spec.md's own line requires. "Import/reverse engineer" is deliberately
//   **absent**, not merely disabled: its own concrete surface is the import
//   wizard, `specs/reverse-engineering/tasks.md` task 21, itself still
//   unexecuted (this task, 20, only lands the shell) — there is no dialog
//   this entry could open yet, exactly the "shell never shows dead entries"
//   case the exception names, evaluated at the granularity of the actual
//   surface a click needs (the wizard), not the coarser "is
//   reverse-engineering as a whole in progress" question (this shell itself
//   is also part of that same feature, and obviously must exist before its
//   own task finishes). Task 21 adds this entry alongside the wizard it
//   opens. "Generate DDL" / "Sync" / "Drift check" belong to
//   `ddl-generation`/`live-sync` (positions 8-9), not started — absent.
//
// No new bridge/state was added for any of this: which entries exist is a
// static, compile-time fact at this point in the execution order (nothing
// here toggles at runtime as a sibling feature lands mid-session — a
// landing feature is a new commit, not a live event), so the menu bar below
// is plain, declarative QML composition over the bridges each landed
// feature already exposes — no runtime "menu registration" mechanism was
// invented for this.
ApplicationWindow {
    id: appWindow

    required property DefinitionsModel definitionsModel
    required property ConnectionManagerBridge connectionManagerBridge
    required property TranslationBridge translationBridge
    required property UndoHistoryBridge undoHistoryBridge

    visible: true
    width: 1024
    height: 720
    title: {
        appWindow.translationBridge.revision;
        return appWindow.translationBridge.tr("app-window-title");
    }

    menuBar: MenuBar {
        Menu {
            title: {
                appWindow.translationBridge.revision;
                return appWindow.translationBridge.tr("workspace-menu-project");
            }

            MenuItem {
                action: quitAction
            }
        }

        Menu {
            title: {
                appWindow.translationBridge.revision;
                return appWindow.translationBridge.tr("workspace-menu-edit");
            }

            MenuItem {
                action: undoRedoController.undoAction
            }
            MenuItem {
                action: undoRedoController.redoAction
            }
        }

        Menu {
            title: {
                appWindow.translationBridge.revision;
                return appWindow.translationBridge.tr("workspace-menu-database");
            }

            MenuItem {
                text: {
                    appWindow.translationBridge.revision;
                    return appWindow.translationBridge.tr("workspace-menu-database-connections");
                }
                onTriggered: connectionsDialog.open()
            }
        }
    }

    header: ToolBar {
        RowLayout {
            anchors.fill: parent
            anchors.margins: 4

            Item {
                Layout.fillWidth: true
            }

            ToolButton {
                id: settingsButton

                text: {
                    appWindow.translationBridge.revision;
                    return appWindow.translationBridge.tr("app-settings-button");
                }
                onClicked: settingsDialog.open()
            }
        }
    }

    // Ordinary literal shortcut strings ("Ctrl+Q" here, "Ctrl+Z"/
    // "Ctrl+Shift+Z" inside `UndoRedoController`), not `StandardKey.Quit`/
    // `StandardKey.Undo`/`StandardKey.Redo`: mirrors
    // `UndoRedoController.qml`'s own documented rationale exactly — this
    // project's Wayland-only, Linux-only baseline (AGENTS.md) makes the
    // literal combinations unambiguous, and `StandardKey` resolution
    // additionally depends on a platform theme's key-binding table the
    // offscreen QPA platform this crate's own tests run under does not
    // reliably provide. Declared as a plain child object here (QT-QML.md's
    // attribute-order convention places object properties like `menuBar:`/
    // `header:` above plain child objects); `menuBar`'s own `MenuItem`
    // above resolves `quitAction`/`undoRedoController` by `id` regardless of
    // this file's own textual order — QML's own id/binding resolution is
    // lazy, not declaration-order-dependent.
    Action {
        id: quitAction

        text: {
            appWindow.translationBridge.revision;
            return appWindow.translationBridge.tr("workspace-menu-project-quit");
        }
        shortcut: "Ctrl+Q"
        onTriggered: Qt.quit()
    }

    UndoRedoController {
        id: undoRedoController

        bridge: appWindow.undoHistoryBridge
        translationBridge: appWindow.translationBridge
    }

    WorkspaceEmptyState {
        anchors.fill: parent
        translationBridge: appWindow.translationBridge
        onManageConnectionsRequested: connectionsDialog.open()
    }

    ConnectionsDialog {
        id: connectionsDialog

        definitionsModel: appWindow.definitionsModel
        connectionManagerBridge: appWindow.connectionManagerBridge
        translationBridge: appWindow.translationBridge
    }

    SettingsDialog {
        id: settingsDialog

        translationBridge: appWindow.translationBridge
    }
}
