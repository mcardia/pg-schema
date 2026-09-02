pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// The loaded workspace's structure (`specs/reverse-engineering/tasks.md`
// task 22, spec.md's own "Model handoff" FR): one diagram tab per imported
// schema, with a single entity tree on the left, collapsible per schema —
// this component owns exactly that structure/data presentation, over
// `WorkspaceModel` (`crates/ui/src/workspace_model.rs`).
//
// Mounted by `main.qml` alongside `WorkspaceEmptyState`, both toggled via
// `visible:` bindings against `workspaceModel.hasModel` — never a `Loader`,
// unlike `ConnectionsDialog`/`ImportWizardDialog`: neither this component
// nor `WorkspaceEmptyState` needs any configured adapter/port before it can
// be safely instantiated (`WorkspaceModel`'s own "No `configure()` step for
// the tree/tab surface itself" doc), so there is no unconfigured-QObject
// panic risk a lazy `Loader` would otherwise exist to defer — this component
// itself, as a whole, stays eagerly mounted exactly as before; only its own
// *per-tab content* below is now lazy.
//
// ## Task 24: mounting `DiagramCanvas.qml` into the tab content area
//
// `specs/diagram-layout/tasks.md` task 24 replaces this file's own former
// tab-content placeholder `Label` (`tabPlaceholderLabel`, honestly labeled
// "diagram rendering ... a later feature" — that feature has now landed)
// with a real, per-schema `DiagramCanvas.qml` instance, over a real,
// per-schema `DiagramLayoutController`/`DiagramTableModel`/
// `DiagramConnectorModel` triple `ui::workspace_model::qobject::WorkspaceModel`
// now builds eagerly, for every schema, right when a real import lands
// (`crate::workspace_model`'s own "Task 24" module-doc section has the full
// design and its own reasoning for why that construction is eager while
// only the QML rendering surface below stays lazy). Mirrors
// `DiagramCanvas.qml`'s own module-doc recommendation ("mount this behind
// `SchemaWorkspace.qml`'s per-tab lazy content area") and
// `ConnectionsDialog.qml`'s own established `Loader { active: ... }` idiom
// (that file's own doc), adapted to *N* independent per-tab surfaces rather
// than one single dialog:
//
// - **One `Loader` per schema tab** (`diagramTabRepeater`, below), not one
//   shared `Loader` reloaded on tab switch: `crate::diagram_layout_controller`'s
//   own `LayoutHistory`/`layout_snapshot` are genuinely per-instance,
//   in-memory state (that file's own "in-memory-only persistence scope"
//   section) — reloading a single shared controller on every tab switch
//   would discard whichever schema tab is not currently focused, a real
//   regression against spec.md's own undo-integration acceptance criterion.
// - **"Activate once, never deactivate."** Each `Loader`'s own `active`
//   binding is `hasDiagramTab(index) && (index === schemaTabBar.currentIndex
//   || everActivated)` — `everActivated` latches `true` the first time
//   `active` ever becomes `true` and never resets, so a schema tab, once
//   visited, keeps its own real `DiagramCanvas.qml` instance alive (and
//   therefore its own controller's `LayoutHistory`) for the rest of the
//   session, regardless of how many times the user switches away and back.
//   Only `visible` (`index === schemaTabBar.currentIndex`) toggles on every
//   switch — the underlying `DiagramLayoutController`/models, and the
//   mounted `DiagramCanvas.qml` item itself once created, are never touched.
// - **`hasDiagramTab` guards every `Loader`'s own `active` binding.** A
//   `WorkspaceModel` never `configureDiagramLayout`d (every pre-existing
//   shell/tree QML test in this crate, none of which needs a real diagram)
//   must keep behaving exactly as before this task — `hasDiagramTab`
//   returning `false` for every schema in that case is what keeps every
//   `Loader` inactive, so `DiagramCanvas.qml` is never instantiated with an
//   invalid `layoutController`/`tableModel`/`connectorModel`
//   (`ui::workspace_model`'s own `hasDiagramTab` doc).
//
// ## The recovery-warning race, reopened — and its own fix
//
// `DiagramCanvas.qml`'s own module doc ("Task 22") already names the exact
// race mounting this component behind a lazy `Loader` reopens: its own
// one-shot `Component.onCompleted` → `takeRecoveryWarning()` drain only
// ever runs once a given schema's own `Loader` actually activates — a
// schema the user never visits never runs it, so a genuinely pending
// corrupt-layout-data warning (spec.md's own unconditional "Missing or
// corrupt layout data: automatic layout with a warning — never a crash"
// exception — not "a warning, if the user happens to open that tab") could
// sit forever undrained, exactly the "might never actually mount" race
// `ConnectionManager.qml`'s own `main.qml` fix (commit `99b6b99`) already
// solved once for the connection-management surface. Applied here, adapted
// to *N* independent per-tab surfaces rather than one single dialog: each
// `Loader`'s own `Component.onCompleted` — which fires the moment the
// `Loader` itself is *created* by `diagramTabRepeater`, independent of its
// own `active` state — peeks (non-consuming) at `workspaceModel.diagramLayoutControllerHasRecoveryWarning(index)`
// and, if pending, sets `everActivated = true` immediately, forcing that
// tab's own `Loader` to activate (and therefore its own `DiagramCanvas.qml`'s
// real, one-shot drain to run) even though the user has never manually
// switched to it.
//
// **One deliberate difference from `main.qml`'s own fix**: that fix also
// forces the surface *visible* (`connectionsDialog.open()`), since a single
// global warning has one natural place to appear (a modal dialog that hides
// nothing else). This fix does not force `schemaTabBar.currentIndex` to
// switch to the warned schema's own tab: with *N* independent, mutually
// exclusive tabs, forcibly yanking the user away from whatever schema they
// are already looking at — possibly mid-task — to show a background
// corrupt-data notice for a *different* schema (and ambiguously so, if more
// than one schema has a pending warning at once) would be a real UX
// regression `ConnectionsDialog`'s own single-surface design never had to
// weigh. Forcing only *instantiation* — never visibility — still delivers
// the guarantee that actually matters: the one-shot drain always runs, so
// the warning is never silently lost, and it becomes visible the moment the
// user does look at that tab (its own `DiagramCanvas.qml`'s `recoveryWarningLabel`
// was already populated by the time that tab's `Loader` first activated,
// whether that activation came from a real tab switch or from this peek).
//
// No real `LayoutStore` adapter exists in this codebase yet
// (`specs/project-save-load/` is 0/14), so `configure_layout_store` is not
// wired into any real controller in production today — this fix is
// currently unreachable through the real, shipped app, but structurally
// correct and tested (via a `FakeLayoutStore`, this crate's own established
// idiom) for the moment a real one lands.
//
// ## The entity tree: a flattened `ListView`, not a `TreeView`
//
// `WorkspaceModel`'s own module doc has the full toolchain investigation
// (`crate::workspace_model_state`'s doc, in full): this crate's pinned
// `cxx-qt`/`cxx-qt-lib` 0.9.1 cannot construct the non-root `QModelIndex`
// values a real `QAbstractItemModel`-backed `TreeView` needs, so the tree
// is instead one flattened `QAbstractListModel`, rendered here by a plain
// `ListView` — still real model/view, never a `Repeater` over unbounded
// data (docs/standards/QT-QML.md's own Performance section), with each
// row's own `depth` role driving this delegate's indentation.
Item {
    id: root

    required property WorkspaceModel workspaceModel
    required property TranslationBridge translationBridge
    property EditSessionBridge editSession

    readonly property alias entityTreeView: entityTreeView
    readonly property alias schemaTabBar: schemaTabBar
    readonly property alias diagramTabRepeater: diagramTabRepeater
    readonly property alias treeContextMenu: treeContextMenu
    readonly property alias editorHost: editorHostLoader.item

    function tr(key, args) {
        root.translationBridge.revision;
        return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
    }

    function schemaNameAt(index) {
        return root.workspaceModel.schemaNames[index];
    }

    function openCreate(kind, schema, table) {
        if (root.workspaceModel.editingLocked)
            return;
        if (editorHostLoader.item)
            editorHostLoader.item.openCreate(kind, schema, table);
    }

    function openEdit(kind, schema, name, table) {
        if (root.workspaceModel.editingLocked)
            return;
        if (editorHostLoader.item)
            editorHostLoader.item.openEdit(kind, schema, name, table);
    }

    function openDelete(kind, schema, name, table) {
        if (root.workspaceModel.editingLocked)
            return;
        if (editorHostLoader.item)
            editorHostLoader.item.openDelete(kind, schema, name, table);
    }

    Binding {
        target: root.editSession
        property: "editingLocked"
        value: root.workspaceModel.editingLocked
        when: root.editSession !== null
    }

    Loader {
        id: editorHostLoader

        active: root.editSession !== null
        sourceComponent: EntityEditorHost {
            translationBridge: root.translationBridge
            session: root.editSession
            workspaceModel: root.workspaceModel
        }
    }

    Label {
        id: editingLockedBanner

        z: 1
        visible: root.workspaceModel.editingLocked
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        padding: 8
        wrapMode: Text.WordWrap
        text: {
            root.translationBridge.revision;
            return root.tr("edit-locked-import");
        }
    }

    RowLayout {
        anchors.fill: parent
        anchors.topMargin: editingLockedBanner.visible ? editingLockedBanner.height : 0
        spacing: 0

        // --- The single entity tree, on the left -------------------------
        ListView {
            id: entityTreeView

            Layout.preferredWidth: 280
            Layout.minimumWidth: 200
            Layout.fillHeight: true
            clip: true
            model: root.workspaceModel

            ScrollBar.vertical: ScrollBar {}

            delegate: ItemDelegate {
                id: treeDelegateRoot

                required property int index
                required property var model

                width: entityTreeView.width
                leftPadding: 12 + treeDelegateRoot.model.depth * 16
                text: {
                    if (treeDelegateRoot.model.rowKind === 1) {
                        return root.tr(treeDelegateRoot.model.groupKey) + " (" + treeDelegateRoot.model.entityCount + ")";
                    }
                    if (treeDelegateRoot.model.rowKind === 0) {
                        return (treeDelegateRoot.model.expanded ? "▾ " : "▸ ") + treeDelegateRoot.model.displayText;
                    }
                    return treeDelegateRoot.model.displayText;
                }
                onClicked: {
                    if (treeDelegateRoot.model.rowKind === 0) {
                        root.workspaceModel.toggleSchema(treeDelegateRoot.model.schemaIndex);
                    }
                }

                TapHandler {
                    acceptedButtons: Qt.RightButton
                    onTapped: {
                        treeContextMenu.rowKind = treeDelegateRoot.model.rowKind;
                        treeContextMenu.entityKind = treeDelegateRoot.model.entityKind;
                        treeContextMenu.schemaName = root.schemaNameAt(treeDelegateRoot.model.schemaIndex);
                        treeContextMenu.entityName = treeDelegateRoot.model.displayText;
                        treeContextMenu.popup();
                    }
                }

                TapHandler {
                    acceptedButtons: Qt.LeftButton
                    exclusiveSignals: TapHandler.DoubleTap
                    onDoubleTapped: {
                        const kind = treeDelegateRoot.model.entityKind;
                        const schema = root.schemaNameAt(treeDelegateRoot.model.schemaIndex);
                        const name = treeDelegateRoot.model.displayText;
                        if (treeDelegateRoot.model.rowKind === 0)
                            root.openEdit("schema", schema, name, "");
                        else if (treeDelegateRoot.model.rowKind === 2)
                            root.openEdit(kind, schema, name, "");
                    }
                }
            }
        }

        // --- One tab per schema, on the right -----------------------------
        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 0

            TabBar {
                id: schemaTabBar

                Layout.fillWidth: true

                Repeater {
                    model: root.workspaceModel.schemaNames

                    TabButton {
                        required property string modelData

                        text: modelData
                    }
                }
            }

            // --- Task 24: one real diagram per schema tab, mounted lazily,
            // behind one Loader per schema — module doc's own "Task 24:
            // mounting DiagramCanvas.qml" and "The recovery-warning race"
            // sections have the full design. -------------------------------
            Item {
                id: tabContentArea

                Layout.fillWidth: true
                Layout.fillHeight: true
                visible: schemaTabBar.count > 0

                Repeater {
                    id: diagramTabRepeater

                    model: root.workspaceModel.schemaNames

                    Loader {
                        id: diagramLoader

                        required property int index

                        // Latches `true` the first time `active` ever
                        // becomes `true` and never resets — module doc's
                        // own "Activate once, never deactivate" bullet.
                        property bool everActivated: false

                        anchors.fill: parent
                        // `hasDiagramTab` guards against ever instantiating
                        // `DiagramCanvas` with an invalid controller — module
                        // doc's own "hasDiagramTab guards" bullet.
                        active: root.workspaceModel.hasDiagramTab(diagramLoader.index) && (diagramLoader.index === schemaTabBar.currentIndex || diagramLoader.everActivated)
                        visible: diagramLoader.index === schemaTabBar.currentIndex
                        onActiveChanged: {
                            if (diagramLoader.active) {
                                diagramLoader.everActivated = true;
                            }
                        }

                        // Module doc's own "The recovery-warning race,
                        // reopened" section: fires once, when this `Loader`
                        // is *created* by `diagramTabRepeater` — independent
                        // of `active` — so a schema whose own controller
                        // already has a pending corrupt-layout-data warning
                        // gets force-activated, guaranteeing
                        // `DiagramCanvas.qml`'s own one-shot
                        // `takeRecoveryWarning()` drain reliably runs even
                        // if the user never manually visits this tab.
                        //
                        // `Qt.callLater(...)`, not a direct assignment
                        // inline: mirrors `crates/app/tests/
                        // diagram_layout_end_to_end_smoke_integration.rs`'s
                        // own `CONTROLLER_QML` precedent
                        // (`Component.onCompleted: Qt.callLater(function ()
                        // {...})`) — deferring a side effect that itself
                        // triggers *another* object's own construction
                        // (setting `everActivated`, which synchronously
                        // instantiates `DiagramCanvas` via `active`'s own
                        // binding) out of this `Loader`'s own completion
                        // phase, rather than assuming that nested
                        // construction is risk-free from directly inside
                        // `Component.onCompleted`.
                        Component.onCompleted: Qt.callLater(function () {
                            if (root.workspaceModel.diagramLayoutControllerHasRecoveryWarning(diagramLoader.index)) {
                                diagramLoader.everActivated = true;
                            }
                        })

                        sourceComponent: DiagramCanvas {
                            tableModel: root.workspaceModel.diagramTableModelFor(diagramLoader.index)
                            connectorModel: root.workspaceModel.diagramConnectorModelFor(diagramLoader.index)
                            layoutController: root.workspaceModel.diagramLayoutControllerFor(diagramLoader.index)
                            translationBridge: root.translationBridge
                            schemaName: root.schemaNameAt(diagramLoader.index)
                            editingLocked: root.workspaceModel.editingLocked
                            onCreateTableRequested: root.openCreate("table", schemaName, "")
                            onCreateViewRequested: root.openCreate("view", schemaName, "")
                            onCreateMaterializedViewRequested: root.openCreate("materializedView", schemaName, "")
                            onEditNodeRequested: name => {
                                if (editorHostLoader.item)
                                    editorHostLoader.item.openDiagramEdit(schemaName, name);
                            }
                            onDeleteNodeRequested: name => {
                                if (editorHostLoader.item)
                                    editorHostLoader.item.openDiagramDelete(schemaName, name);
                            }
                        }
                    }
                }
            }
        }
    }

    Menu {
        id: treeContextMenu

        property int rowKind: 0
        property string entityKind: ""
        property string schemaName: ""
        property string entityName: ""
        property var nestedConstraintNames: []
        property var nestedIndexNames: []
        property var nestedTriggerNames: []
        property var nestedPartitionNames: []
        property var nestedRlsPolicyNames: []
        property var nestedExtensionNames: []
        property bool editingAllowed: !root.workspaceModel.editingLocked

        function tr(key) {
            root.translationBridge.revision;
            return root.translationBridge.tr(key);
        }

        onAboutToShow: {
            const wm = root.workspaceModel;
            const tableRow = treeContextMenu.rowKind === 2 && treeContextMenu.entityKind === "table";
            if (wm && tableRow) {
                const schema = treeContextMenu.schemaName;
                const table = treeContextMenu.entityName;
                treeContextMenu.nestedConstraintNames = wm.nestedEntityNames(schema, table, "constraint");
                treeContextMenu.nestedIndexNames = wm.nestedEntityNames(schema, table, "index");
                treeContextMenu.nestedTriggerNames = wm.nestedEntityNames(schema, table, "trigger");
                treeContextMenu.nestedPartitionNames = wm.nestedEntityNames(schema, table, "partition");
                treeContextMenu.nestedRlsPolicyNames = wm.nestedEntityNames(schema, table, "rlsPolicy");
            } else {
                treeContextMenu.nestedConstraintNames = [];
                treeContextMenu.nestedIndexNames = [];
                treeContextMenu.nestedTriggerNames = [];
                treeContextMenu.nestedPartitionNames = [];
                treeContextMenu.nestedRlsPolicyNames = [];
            }
            if (wm && treeContextMenu.rowKind === 0)
                treeContextMenu.nestedExtensionNames = wm.extensionNames();
            else
                treeContextMenu.nestedExtensionNames = [];
        }

        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 2 || treeContextMenu.rowKind === 0
            text: treeContextMenu.tr("edit-context-edit")
            onTriggered: {
                const kind = treeContextMenu.rowKind === 0 ? "schema" : treeContextMenu.entityKind;
                root.openEdit(kind, treeContextMenu.schemaName, treeContextMenu.entityName, "");
            }
        }
        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 2 || treeContextMenu.rowKind === 0
            text: treeContextMenu.tr("edit-context-delete")
            onTriggered: {
                const kind = treeContextMenu.rowKind === 0 ? "schema" : treeContextMenu.entityKind;
                root.openDelete(kind, treeContextMenu.schemaName, treeContextMenu.entityName, "");
            }
        }
        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 0
            text: treeContextMenu.tr("edit-context-create-schema")
            onTriggered: root.openCreate("schema", "", "")
        }
        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 0
            text: treeContextMenu.tr("edit-context-create-table")
            onTriggered: root.openCreate("table", treeContextMenu.schemaName, "")
        }
        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 0
            text: treeContextMenu.tr("edit-context-create-view")
            onTriggered: root.openCreate("view", treeContextMenu.schemaName, "")
        }
        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 0
            text: treeContextMenu.tr("edit-context-create-materialized-view")
            onTriggered: root.openCreate("materializedView", treeContextMenu.schemaName, "")
        }
        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 0
            text: treeContextMenu.tr("edit-context-create-function")
            onTriggered: root.openCreate("function", treeContextMenu.schemaName, "")
        }
        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 0
            text: treeContextMenu.tr("edit-context-create-procedure")
            onTriggered: root.openCreate("procedure", treeContextMenu.schemaName, "")
        }
        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 0
            text: treeContextMenu.tr("edit-context-create-sequence")
            onTriggered: root.openCreate("sequence", treeContextMenu.schemaName, "")
        }
        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 0
            text: treeContextMenu.tr("edit-context-create-enum")
            onTriggered: root.openCreate("enum", treeContextMenu.schemaName, "")
        }
        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 0
            text: treeContextMenu.tr("edit-context-create-domain")
            onTriggered: root.openCreate("domain", treeContextMenu.schemaName, "")
        }
        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 0
            text: treeContextMenu.tr("edit-context-create-composite")
            onTriggered: root.openCreate("composite", treeContextMenu.schemaName, "")
        }
        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 0
            text: treeContextMenu.tr("edit-context-create-extension")
            onTriggered: root.openCreate("extension", treeContextMenu.schemaName, "")
        }
        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 1
            text: {
                switch (treeContextMenu.entityKind) {
                case "view":
                    return treeContextMenu.tr("edit-context-create-view");
                case "materializedView":
                    return treeContextMenu.tr("edit-context-create-materialized-view");
                case "function":
                    return treeContextMenu.tr("edit-context-create-function");
                case "procedure":
                    return treeContextMenu.tr("edit-context-create-procedure");
                case "sequence":
                    return treeContextMenu.tr("edit-context-create-sequence");
                case "enum":
                    return treeContextMenu.tr("edit-context-create-enum");
                case "domain":
                    return treeContextMenu.tr("edit-context-create-domain");
                case "composite":
                    return treeContextMenu.tr("edit-context-create-composite");
                default:
                    return treeContextMenu.tr("edit-context-create-table");
                }
            }
            onTriggered: root.openCreate(treeContextMenu.entityKind, treeContextMenu.schemaName, "")
        }
        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 2 && treeContextMenu.entityKind === "table"
            text: treeContextMenu.tr("edit-context-create-column")
            onTriggered: root.openCreate("column", treeContextMenu.schemaName, treeContextMenu.entityName)
        }
        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 2 && treeContextMenu.entityKind === "table"
            text: treeContextMenu.tr("edit-context-create-constraint")
            onTriggered: root.openCreate("constraint", treeContextMenu.schemaName, treeContextMenu.entityName)
        }
        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 2 && treeContextMenu.entityKind === "table"
            text: treeContextMenu.tr("edit-context-create-index")
            onTriggered: root.openCreate("index", treeContextMenu.schemaName, treeContextMenu.entityName)
        }
        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 2 && treeContextMenu.entityKind === "table"
            text: treeContextMenu.tr("edit-context-create-trigger")
            onTriggered: root.openCreate("trigger", treeContextMenu.schemaName, treeContextMenu.entityName)
        }
        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 2 && treeContextMenu.entityKind === "table"
            text: treeContextMenu.tr("edit-context-create-partition")
            onTriggered: root.openCreate("partition", treeContextMenu.schemaName, treeContextMenu.entityName)
        }
        MenuItem {
            enabled: treeContextMenu.editingAllowed
            visible: treeContextMenu.rowKind === 2 && treeContextMenu.entityKind === "table"
            text: treeContextMenu.tr("edit-context-create-rls-policy")
            onTriggered: root.openCreate("rlsPolicy", treeContextMenu.schemaName, treeContextMenu.entityName)
        }
        Menu {
            id: editConstraintMenu

            enabled: treeContextMenu.editingAllowed
            title: treeContextMenu.tr("edit-context-edit-constraint")
            visible: treeContextMenu.rowKind === 2 && treeContextMenu.entityKind === "table" && treeContextMenu.nestedConstraintNames.length > 0

            Instantiator {
                model: treeContextMenu.nestedConstraintNames
                delegate: MenuItem {
                    enabled: treeContextMenu.editingAllowed
                    required property var modelData
                    text: modelData
                    onTriggered: root.openEdit("constraint", treeContextMenu.schemaName, modelData, treeContextMenu.entityName)
                }
                onObjectAdded: (index, object) => editConstraintMenu.insertItem(index, object)
                onObjectRemoved: (index, object) => editConstraintMenu.removeItem(object)
            }
        }
        Menu {
            id: deleteConstraintMenu

            enabled: treeContextMenu.editingAllowed
            title: treeContextMenu.tr("edit-context-delete-constraint")
            visible: treeContextMenu.rowKind === 2 && treeContextMenu.entityKind === "table" && treeContextMenu.nestedConstraintNames.length > 0

            Instantiator {
                model: treeContextMenu.nestedConstraintNames
                delegate: MenuItem {
                    enabled: treeContextMenu.editingAllowed
                    required property var modelData
                    text: modelData
                    onTriggered: root.openDelete("constraint", treeContextMenu.schemaName, modelData, treeContextMenu.entityName)
                }
                onObjectAdded: (index, object) => deleteConstraintMenu.insertItem(index, object)
                onObjectRemoved: (index, object) => deleteConstraintMenu.removeItem(object)
            }
        }
        Menu {
            id: editIndexMenu

            enabled: treeContextMenu.editingAllowed
            title: treeContextMenu.tr("edit-context-edit-index")
            visible: treeContextMenu.rowKind === 2 && treeContextMenu.entityKind === "table" && treeContextMenu.nestedIndexNames.length > 0

            Instantiator {
                model: treeContextMenu.nestedIndexNames
                delegate: MenuItem {
                    enabled: treeContextMenu.editingAllowed
                    required property var modelData
                    text: modelData
                    onTriggered: root.openEdit("index", treeContextMenu.schemaName, modelData, treeContextMenu.entityName)
                }
                onObjectAdded: (index, object) => editIndexMenu.insertItem(index, object)
                onObjectRemoved: (index, object) => editIndexMenu.removeItem(object)
            }
        }
        Menu {
            id: deleteIndexMenu

            enabled: treeContextMenu.editingAllowed
            title: treeContextMenu.tr("edit-context-delete-index")
            visible: treeContextMenu.rowKind === 2 && treeContextMenu.entityKind === "table" && treeContextMenu.nestedIndexNames.length > 0

            Instantiator {
                model: treeContextMenu.nestedIndexNames
                delegate: MenuItem {
                    enabled: treeContextMenu.editingAllowed
                    required property var modelData
                    text: modelData
                    onTriggered: root.openDelete("index", treeContextMenu.schemaName, modelData, treeContextMenu.entityName)
                }
                onObjectAdded: (index, object) => deleteIndexMenu.insertItem(index, object)
                onObjectRemoved: (index, object) => deleteIndexMenu.removeItem(object)
            }
        }
        Menu {
            id: editTriggerMenu

            enabled: treeContextMenu.editingAllowed
            title: treeContextMenu.tr("edit-context-edit-trigger")
            visible: treeContextMenu.rowKind === 2 && treeContextMenu.entityKind === "table" && treeContextMenu.nestedTriggerNames.length > 0

            Instantiator {
                model: treeContextMenu.nestedTriggerNames
                delegate: MenuItem {
                    enabled: treeContextMenu.editingAllowed
                    required property var modelData
                    text: modelData
                    onTriggered: root.openEdit("trigger", treeContextMenu.schemaName, modelData, treeContextMenu.entityName)
                }
                onObjectAdded: (index, object) => editTriggerMenu.insertItem(index, object)
                onObjectRemoved: (index, object) => editTriggerMenu.removeItem(object)
            }
        }
        Menu {
            id: deleteTriggerMenu

            enabled: treeContextMenu.editingAllowed
            title: treeContextMenu.tr("edit-context-delete-trigger")
            visible: treeContextMenu.rowKind === 2 && treeContextMenu.entityKind === "table" && treeContextMenu.nestedTriggerNames.length > 0

            Instantiator {
                model: treeContextMenu.nestedTriggerNames
                delegate: MenuItem {
                    enabled: treeContextMenu.editingAllowed
                    required property var modelData
                    text: modelData
                    onTriggered: root.openDelete("trigger", treeContextMenu.schemaName, modelData, treeContextMenu.entityName)
                }
                onObjectAdded: (index, object) => deleteTriggerMenu.insertItem(index, object)
                onObjectRemoved: (index, object) => deleteTriggerMenu.removeItem(object)
            }
        }
        Menu {
            id: editPartitionMenu

            enabled: treeContextMenu.editingAllowed
            title: treeContextMenu.tr("edit-context-edit-partition")
            visible: treeContextMenu.rowKind === 2 && treeContextMenu.entityKind === "table" && treeContextMenu.nestedPartitionNames.length > 0

            Instantiator {
                model: treeContextMenu.nestedPartitionNames
                delegate: MenuItem {
                    enabled: treeContextMenu.editingAllowed
                    required property var modelData
                    text: modelData
                    onTriggered: root.openEdit("partition", treeContextMenu.schemaName, modelData, treeContextMenu.entityName)
                }
                onObjectAdded: (index, object) => editPartitionMenu.insertItem(index, object)
                onObjectRemoved: (index, object) => editPartitionMenu.removeItem(object)
            }
        }
        Menu {
            id: deletePartitionMenu

            enabled: treeContextMenu.editingAllowed
            title: treeContextMenu.tr("edit-context-delete-partition")
            visible: treeContextMenu.rowKind === 2 && treeContextMenu.entityKind === "table" && treeContextMenu.nestedPartitionNames.length > 0

            Instantiator {
                model: treeContextMenu.nestedPartitionNames
                delegate: MenuItem {
                    enabled: treeContextMenu.editingAllowed
                    required property var modelData
                    text: modelData
                    onTriggered: root.openDelete("partition", treeContextMenu.schemaName, modelData, treeContextMenu.entityName)
                }
                onObjectAdded: (index, object) => deletePartitionMenu.insertItem(index, object)
                onObjectRemoved: (index, object) => deletePartitionMenu.removeItem(object)
            }
        }
        Menu {
            id: editRlsPolicyMenu

            enabled: treeContextMenu.editingAllowed
            title: treeContextMenu.tr("edit-context-edit-rls-policy")
            visible: treeContextMenu.rowKind === 2 && treeContextMenu.entityKind === "table" && treeContextMenu.nestedRlsPolicyNames.length > 0

            Instantiator {
                model: treeContextMenu.nestedRlsPolicyNames
                delegate: MenuItem {
                    enabled: treeContextMenu.editingAllowed
                    required property var modelData
                    text: modelData
                    onTriggered: root.openEdit("rlsPolicy", treeContextMenu.schemaName, modelData, treeContextMenu.entityName)
                }
                onObjectAdded: (index, object) => editRlsPolicyMenu.insertItem(index, object)
                onObjectRemoved: (index, object) => editRlsPolicyMenu.removeItem(object)
            }
        }
        Menu {
            id: deleteRlsPolicyMenu

            enabled: treeContextMenu.editingAllowed
            title: treeContextMenu.tr("edit-context-delete-rls-policy")
            visible: treeContextMenu.rowKind === 2 && treeContextMenu.entityKind === "table" && treeContextMenu.nestedRlsPolicyNames.length > 0

            Instantiator {
                model: treeContextMenu.nestedRlsPolicyNames
                delegate: MenuItem {
                    enabled: treeContextMenu.editingAllowed
                    required property var modelData
                    text: modelData
                    onTriggered: root.openDelete("rlsPolicy", treeContextMenu.schemaName, modelData, treeContextMenu.entityName)
                }
                onObjectAdded: (index, object) => deleteRlsPolicyMenu.insertItem(index, object)
                onObjectRemoved: (index, object) => deleteRlsPolicyMenu.removeItem(object)
            }
        }
        Menu {
            id: editExtensionMenu

            enabled: treeContextMenu.editingAllowed
            title: treeContextMenu.tr("edit-context-edit-extension")
            visible: treeContextMenu.rowKind === 0 && treeContextMenu.nestedExtensionNames.length > 0

            Instantiator {
                model: treeContextMenu.nestedExtensionNames
                delegate: MenuItem {
                    enabled: treeContextMenu.editingAllowed
                    required property var modelData
                    text: modelData
                    onTriggered: root.openEdit("extension", treeContextMenu.schemaName, modelData, "")
                }
                onObjectAdded: (index, object) => editExtensionMenu.insertItem(index, object)
                onObjectRemoved: (index, object) => editExtensionMenu.removeItem(object)
            }
        }
        Menu {
            id: deleteExtensionMenu

            enabled: treeContextMenu.editingAllowed
            title: treeContextMenu.tr("edit-context-delete-extension")
            visible: treeContextMenu.rowKind === 0 && treeContextMenu.nestedExtensionNames.length > 0

            Instantiator {
                model: treeContextMenu.nestedExtensionNames
                delegate: MenuItem {
                    enabled: treeContextMenu.editingAllowed
                    required property var modelData
                    text: modelData
                    onTriggered: root.openDelete("extension", treeContextMenu.schemaName, modelData, "")
                }
                onObjectAdded: (index, object) => deleteExtensionMenu.insertItem(index, object)
                onObjectRemoved: (index, object) => deleteExtensionMenu.removeItem(object)
            }
        }
    }
}
