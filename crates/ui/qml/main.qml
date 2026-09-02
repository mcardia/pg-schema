import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs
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
// - **Project**: `project-save-load` (position 6) registers Open (Ctrl+O),
//   Recents, Save (Ctrl+S), Save As, Close project, then Quit (Ctrl+Q).
//   Actions come from `ProjectController.qml`; folder pickers are
//   `QtQuick.Dialogs.FolderDialog` (project is a directory). A dirty
//   project prompts Save / Discard / Cancel on Close and on window close.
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
    required property ProjectBridge projectBridge
    required property EditSessionBridge editSessionBridge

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
    readonly property alias closePromptVisible: closePrompt.visible
    readonly property alias saveAsConfirmVisible: saveAsConfirmDialog.visible
    readonly property bool projectDirty: projectBridge.dirty
    readonly property alias recentsRecoveryVisible: recentsRecoveryDialog.visible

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
        if (appWindow.projectBridge.hasRecoveryWarning()) {
            recentsRecoveryDialog.open();
            appWindow.projectBridge.takeRecoveryWarning();
        }
        appWindow.projectBridge.refreshRecents();
    }

    visible: true
    width: 1024
    height: 720
    title: {
        appWindow.translationBridge.revision;
        appWindow.projectBridge.dirty;
        appWindow.projectBridge.hasProject;
        if (appWindow.projectBridge.hasProject && appWindow.projectBridge.dirty) {
            return appWindow.translationBridge.tr("app-window-title-dirty");
        }
        return appWindow.translationBridge.tr("app-window-title");
    }

    onClosing: close => {
        if (appWindow.projectBridge.hasProject && appWindow.projectBridge.dirty) {
            close.accepted = false;
            projectController.requestClose("window");
        }
    }

    menuBar: MenuBar {
        Menu {
            title: {
                appWindow.translationBridge.revision;
                return appWindow.translationBridge.tr("workspace-menu-project");
            }

            MenuItem {
                action: projectController.openAction
            }
            Menu {
                id: recentsMenu

                title: {
                    appWindow.translationBridge.revision;
                    return appWindow.translationBridge.tr("workspace-menu-project-recent");
                }

                MenuItem {
                    enabled: false
                    visible: appWindow.projectBridge.recentCount === 0
                    text: {
                        appWindow.translationBridge.revision;
                        return appWindow.translationBridge.tr("workspace-menu-project-recent-empty");
                    }
                }
            }
            MenuItem {
                action: projectController.saveAction
            }
            MenuItem {
                action: projectController.saveAsAction
            }
            MenuItem {
                action: projectController.closeAction
            }
            MenuSeparator {}
            MenuItem {
                action: projectController.quitAction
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
    UndoRedoController {
        id: undoRedoController

        bridge: appWindow.undoHistoryBridge
        translationBridge: appWindow.translationBridge
        editSession: appWindow.editSessionBridge
    }

    ProjectController {
        id: projectController

        bridge: appWindow.projectBridge
        translationBridge: appWindow.translationBridge
        workspaceModel: appWindow.workspaceModel
        onOpenFolderRequested: openFolderDialog.active = true
        onSaveAsFolderRequested: saveAsFolderDialog.active = true
        onClosePromptRequested: closePrompt.open()
        onSaveAsConfirmRequested: saveAsConfirmDialog.open()
        onErrorRequested: (messageKey, detail) => {
            errorDialog.messageKey = messageKey;
            errorDialog.messageArgs = {
                "detail": detail
            };
            errorDialog.open();
        }
        onMissingRecentRequested: missingRecentDialog.open()
        onRecentsRecoveryRequested: recentsRecoveryDialog.open()
    }

    Instantiator {
        model: appWindow.projectBridge.recentCount
        delegate: MenuItem {
            required property int index
            text: {
                appWindow.translationBridge.revision;
                var path = appWindow.projectBridge.recentPaths[index];
                var missing = appWindow.projectBridge.recentMissing[index] === "true";
                if (missing) {
                    return path + " — " + appWindow.translationBridge.tr("workspace-empty-state-recent-missing");
                }
                return path;
            }
            onTriggered: {
                var path = appWindow.projectBridge.recentPaths[index];
                var missing = appWindow.projectBridge.recentMissing[index] === "true";
                projectController.openRecent(path, missing);
            }
        }
        onObjectAdded: (index, object) => recentsMenu.insertItem(index + 1, object)
        onObjectRemoved: (index, object) => recentsMenu.removeItem(object)
    }

    Connections {
        target: appWindow.undoHistoryBridge

        function onRestored(changedModelIds, changedLayoutIds) {
            appWindow.projectBridge.refreshDirty();
        }
        function onCanUndoChanged() {
            appWindow.projectBridge.refreshDirty();
        }
        function onCanRedoChanged() {
            appWindow.projectBridge.refreshDirty();
        }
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
        projectBridge: appWindow.projectBridge
        onManageConnectionsRequested: connectionsDialog.open()
        onImportRequested: importWizardDialog.open()
        onOpenProjectRequested: projectController.openAction.trigger()
        onOpenRecentRequested: (path, missing) => projectController.openRecent(path, missing)
    }

    SchemaWorkspace {
        id: schemaWorkspace

        anchors.fill: parent
        visible: appWindow.workspaceModel.hasModel
        workspaceModel: appWindow.workspaceModel
        translationBridge: appWindow.translationBridge
        editSession: appWindow.editSessionBridge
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

    ProjectClosePrompt {
        id: closePrompt

        translationBridge: appWindow.translationBridge
        onAccepted: projectController.confirmCloseSave()
        onDiscarded: projectController.confirmCloseDiscard()
        onRejected: projectController.cancelClose()
    }

    ProjectYesNoDialog {
        id: saveAsConfirmDialog

        translationBridge: appWindow.translationBridge
        titleKey: "project-save-as-confirm-title"
        messageKey: "project-save-as-confirm-message"
        onAccepted: projectController.confirmSaveAs()
        onRejected: projectController.cancelClose()
    }

    ProjectMessageDialog {
        id: errorDialog

        translationBridge: appWindow.translationBridge
        titleKey: "project-error-dialog-title"
        messageKey: "error-generic"
    }

    ProjectYesNoDialog {
        id: missingRecentDialog

        translationBridge: appWindow.translationBridge
        titleKey: "project-recent-missing-title"
        messageKey: "project-recent-missing-message"
        onAccepted: projectController.removePendingMissing()
    }

    ProjectMessageDialog {
        id: recentsRecoveryDialog

        translationBridge: appWindow.translationBridge
        titleKey: "project-recents-recovery-title"
        messageKey: "project-recents-recovery-message"
    }

    Loader {
        id: openFolderDialog

        active: false
        sourceComponent: FolderDialog {
            title: {
                appWindow.translationBridge.revision;
                return appWindow.translationBridge.tr("project-open-dialog-title");
            }
            onAccepted: {
                appWindow.projectBridge.load(projectController.folderPath(selectedFolder));
                openFolderDialog.active = false;
            }
            onRejected: openFolderDialog.active = false
        }
        onLoaded: item.open()
    }

    Loader {
        id: saveAsFolderDialog

        active: false
        sourceComponent: FolderDialog {
            title: {
                appWindow.translationBridge.revision;
                return appWindow.translationBridge.tr("project-save-as-dialog-title");
            }
            onAccepted: {
                projectController.saveAsUnconfirmed(projectController.folderPath(selectedFolder));
                saveAsFolderDialog.active = false;
            }
            onRejected: {
                projectController.cancelClose();
                saveAsFolderDialog.active = false;
            }
        }
        onLoaded: item.open()
    }
}
