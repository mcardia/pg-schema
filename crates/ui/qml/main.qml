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
//   re-host spec.md's own line requires. "Import…" is present too, as of
//   task 21 (`specs/reverse-engineering/tasks.md`), opening
//   `ImportWizardDialog.qml` — the concrete surface task 20's own comment
//   here named as the reason this entry stayed absent until now.
//   "Generate DDL" / "Sync" / "Drift check" belong to
//   `ddl-generation`/`live-sync` (positions 8-9), not started — absent.
//
// No new bridge/state was added for any of this: which entries exist is a
// static, compile-time fact at this point in the execution order (nothing
// here toggles at runtime as a sibling feature lands mid-session — a
// landing feature is a new commit, not a live event), so the menu bar below
// is plain, declarative QML composition over the bridges each landed
// feature already exposes — no runtime "menu registration" mechanism was
// invented for this.
//
// ## Auto-opening the Connections dialog on a pending recovery warning
//
// A later, cross-feature regression fix (ordered directly by the operator,
// not one of this feature's own `tasks.md` items — see `ApplicationWindow`'s
// own `Component.onCompleted` below for the full rationale) adds exactly
// one thing to the picture above: a startup-time, non-consuming peek at
// `definitionsModel.hasRecoveryWarning()` that auto-opens
// `connectionsDialog` when a corrupt-`connections.json` recovery is
// pending, so spec.md's "a corrupt definitions file starts the app with an
// empty list plus a warning" reaches the user without requiring a manual
// Database > Connections click first. This adds one small piece of bridge
// surface (`DefinitionsModel::hasRecoveryWarning`,
// `crates/ui/src/definitions_model.rs`) but changes no menu entry's
// existence or wiring above.
ApplicationWindow {
    id: appWindow

    required property DefinitionsModel definitionsModel
    required property ConnectionManagerBridge connectionManagerBridge
    required property TranslationBridge translationBridge
    required property UndoHistoryBridge undoHistoryBridge
    required property ImportWizardBridge importWizardBridge
    required property WorkspaceModel workspaceModel

    // Exposes the re-hosted Connections dialog's open state as a plain,
    // public property, so `crates/ui/tests/` can observe whether the
    // auto-open below actually happened without an `objectName`-based
    // lookup (this project never uses those, per
    // `crates/ui/tests/i18n_qml_smoke.rs`'s own module doc). Unlike
    // `UndoRedoController.qml`'s `undoAction`/`redoAction` (consumed by
    // this file's own Edit menu below) or `WorkspaceEmptyState.qml`'s
    // `manageConnectionsAction` (consumed by that component's own Button),
    // this alias has no production consumer of its own — it is this
    // codebase's first property exposed purely for test observability
    // rather than mirroring an existing load-bearing production-API
    // precedent (crates/ui/tests/workspace_empty_state_qml.rs's own
    // module doc: "This is what makes them reachable here without
    // `objectName`" — describing that precedent, not this one).
    readonly property alias connectionsDialogVisible: connectionsDialog.visible

    // Same test-observability rationale as `connectionsDialogVisible`
    // above, for the import wizard dialog (`specs/reverse-engineering/
    // tasks.md` task 21).
    readonly property alias importWizardDialogVisible: importWizardDialog.visible

    // Same test-observability rationale as `connectionsDialogVisible`
    // above, for the loaded-workspace surface
    // (`specs/reverse-engineering/tasks.md` task 22): both this and
    // `WorkspaceEmptyState`'s own visibility (below) are driven by the
    // exact same `workspaceModel.hasModel` binding, so proving one proves
    // the other by construction — this alias is what makes that binding's
    // *actual, live result* observable from a test, not merely its own
    // input property in isolation.
    readonly property alias schemaWorkspaceVisible: schemaWorkspace.visible

    // Cross-feature regression fix, ordered directly by the operator (not
    // one of this feature's own `tasks.md` items): `specs/reverse-
    // engineering/tasks.md` task 20 re-hosted `ConnectionManager.qml`
    // (previously this file's own, always-mounted content) behind
    // `ConnectionsDialog.qml`'s `Loader { active: root.visible }`, so its
    // `Component.onCompleted`/`takeRecoveryWarning` read — the corrupt-
    // `connections.json` warning's sole, one-shot display site
    // (spec.md's own persistence exception; docs/reference/app-config.md's
    // shared corrupt-file-recovery rule) — only ever ran once the user
    // manually opened Database > Connections. A user who never did, in a
    // given session, never saw the warning, even though the underlying
    // event was still logged once at the handling site
    // (`crates/app/src/main.rs`, docs/standards/logging-errors.md's "log
    // once at the handling site" convention) — only its UI-level startup
    // surfacing was gated behind a manual click.
    //
    // The fix: this top level peeks, once at startup, via
    // `DefinitionsModel::hasRecoveryWarning` — a non-consuming read
    // (`crates/ui/src/definitions_model.rs`'s own doc on that invokable) —
    // and auto-opens `connectionsDialog` if a warning is pending, so the
    // user sees it without a manual click. `hasRecoveryWarning` never
    // drains the warning, so `ConnectionManager.qml`'s own
    // `Component.onCompleted`/`takeRecoveryWarning` read remains
    // completely unchanged and still is the warning's actual,
    // one-shot drain-and-display site: opening the dialog here only makes
    // `ConnectionsDialog.qml`'s own `Loader` active, which synchronously
    // instantiates `ConnectionManager` (`Loader.sourceComponent` is an
    // already-compiled inline `Component`, not a URL, so instantiation is
    // synchronous by default — no `asynchronous: true` anywhere in that
    // chain) — so by the time this handler returns, the real read and the
    // real display have already happened, exactly as they always have.
    //
    // Safe to call unconditionally, including against the deliberately
    // unconfigured `DefinitionsModel` `crates/ui/tests/workspace_shell_qml.rs`
    // supplies its own wrapper document (that file's own module doc
    // explains why it stays unconfigured): `hasRecoveryWarning` returns
    // `false` rather than panicking on an unconfigured instance, so that
    // test's own "the Connections dialog must start closed" assertion
    // still holds unchanged.
    Component.onCompleted: {
        if (appWindow.definitionsModel.hasRecoveryWarning()) {
            connectionsDialog.open();
        }
    }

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
            MenuItem {
                text: {
                    appWindow.translationBridge.revision;
                    return appWindow.translationBridge.tr("workspace-menu-database-import");
                }
                onTriggered: importWizardDialog.open()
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

    // Empty-state-versus-loaded-workspace switch (`specs/reverse-engineering/
    // tasks.md` task 22, spec.md's Model handoff FR): both surfaces are
    // eagerly mounted, side by side, and toggled purely by a declarative
    // `visible:` binding against `workspaceModel.hasModel` — no `Loader`,
    // matching `WorkspaceEmptyState`'s own pre-existing, always-mounted
    // shape (task 20) rather than the lazy-`Loader` pattern
    // `ConnectionsDialog`/`ImportWizardDialog` use for their own, different
    // reason (deferring an *unconfigured*-port panic risk that neither
    // `WorkspaceEmptyState` nor `SchemaWorkspace` carries —
    // `SchemaWorkspace.qml`'s own module doc). `workspaceModel.hasModel`
    // starts `false` and flips `true` exactly once `crate::import_wizard`'s
    // own `on_complete` hand-off calls `WorkspaceModel::set_model` after a
    // successful import (`crate::workspace_model`'s own module doc has the
    // full mechanism) — a real `#[qproperty]` with its own `NOTIFY` signal,
    // so both bindings below re-evaluate live, with no polling and no new
    // "workspace registration" mechanism.
    WorkspaceEmptyState {
        anchors.fill: parent
        visible: !appWindow.workspaceModel.hasModel
        translationBridge: appWindow.translationBridge
        onManageConnectionsRequested: connectionsDialog.open()
        onImportRequested: importWizardDialog.open()
    }

    SchemaWorkspace {
        id: schemaWorkspace

        anchors.fill: parent
        visible: appWindow.workspaceModel.hasModel
        workspaceModel: appWindow.workspaceModel
        translationBridge: appWindow.translationBridge
    }

    ConnectionsDialog {
        id: connectionsDialog

        definitionsModel: appWindow.definitionsModel
        connectionManagerBridge: appWindow.connectionManagerBridge
        translationBridge: appWindow.translationBridge
    }

    ImportWizardDialog {
        id: importWizardDialog

        definitionsModel: appWindow.definitionsModel
        connectionManagerBridge: appWindow.connectionManagerBridge
        importWizardBridge: appWindow.importWizardBridge
        translationBridge: appWindow.translationBridge

        // The wizard's own "open Connections" affordance (step 0, no live
        // session yet) re-emits this dialog's `connectionsDialogRequested`
        // signal (`ImportWizardDialog.qml`'s own doc) — this is the one
        // document that mounts both dialogs, so it is the only place that
        // can wire it to the real `connectionsDialog.open()`.
        onConnectionsDialogRequested: connectionsDialog.open()
    }

    SettingsDialog {
        id: settingsDialog

        translationBridge: appWindow.translationBridge
    }
}
