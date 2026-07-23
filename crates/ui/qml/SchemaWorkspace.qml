pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// The loaded workspace's structure (`specs/reverse-engineering/tasks.md`
// task 22, spec.md's own "Model handoff" FR): one diagram tab per imported
// schema, with a single entity tree on the left, collapsible per schema —
// this component owns exactly that structure/data presentation, over
// `WorkspaceModel` (`crates/ui/src/workspace_model.rs`). It deliberately
// owns nothing beyond that: no diagram/ERD canvas rendering, no
// entity-relationship visualization, no layout engine — all of that belongs
// to FR-003/`specs/diagram-layout/` entirely (this feature's own spec.md:
// "Visual rendering of tabs, tree, and diagrams is specced in FR-003"). Each
// tab's own content area is therefore a minimal placeholder, honestly
// labeled as such, rather than any approximation of a real diagram.
//
// Mounted by `main.qml` alongside `WorkspaceEmptyState`, both toggled via
// `visible:` bindings against `workspaceModel.hasModel` — never a `Loader`,
// unlike `ConnectionsDialog`/`ImportWizardDialog`: neither this component
// nor `WorkspaceEmptyState` needs any configured adapter/port before it can
// be safely instantiated (`WorkspaceModel`'s own "No `configure()` step"
// doc), so there is no unconfigured-QObject panic risk a lazy `Loader`
// would otherwise exist to defer.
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

    // Test-observability aliases — the same idiom `main.qml`'s own
    // `connectionsDialogVisible`/`importWizardDialogVisible` and
    // `ImportWizard.qml`'s own `step0FallbackMessageVisible`/
    // `step0OpenConnectionsButtonVisible` already establish: `entityTreeView`/
    // `schemaTabBar`/`tabPlaceholderLabel` are otherwise unreachable from
    // outside this file (a QML `id` is scoped to its own document), so
    // `crates/ui/tests/workspace_model_qml.rs` reads the real, rendered
    // `ListView`/`TabBar`/placeholder `Label` through these rather than any
    // `objectName` lookup.
    readonly property alias entityTreeView: entityTreeView
    readonly property alias schemaTabBar: schemaTabBar
    readonly property alias tabPlaceholderLabel: tabPlaceholderLabel

    function tr(key, args) {
        root.translationBridge.revision;
        return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
    }

    RowLayout {
        anchors.fill: parent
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
                enabled: treeDelegateRoot.model.rowKind !== 1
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

            Label {
                id: tabPlaceholderLabel

                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.margins: 16
                wrapMode: Text.WordWrap
                verticalAlignment: Text.AlignTop
                visible: schemaTabBar.count > 0
                // `schemaTabBar.currentIndex` is not guaranteed to have
                // already settled to a valid row the instant `schemaNames`
                // transitions live from empty to populated (a real import
                // completing against an already-mounted, previously-empty
                // `SchemaWorkspace` — `main.qml` mounts this component
                // eagerly, before any import ever runs, unlike
                // `crates/ui/tests/workspace_model_qml.rs`'s own harness,
                // which always hands this component an already-populated
                // `WorkspaceModel` from its very first evaluation and so
                // never exercises this transition at all): `TabBar`'s own
                // `currentIndex` can briefly read `-1` for the one
                // re-evaluation that fires off the same `schemaNamesChanged`
                // signal this binding itself depends on, before the newly
                // added tab's own completion settles it to `0` on a later
                // pass. Confirmed live — `crates/app/tests/
                // end_to_end_smoke_integration.rs` (task 23), the first test
                // in this repository to drive a real import against an
                // already-mounted, real `main.qml`, surfaced exactly one
                // `Resolver error: Unknown variable: $schemaName` log line
                // per completed import from this expression before this
                // guard existed. Clamping to `0` whenever the index is out
                // of `schemaNames`' own bounds keeps this binding always
                // well-formed and shows the first tab's own placeholder for
                // that one transient evaluation, rather than an
                // interpolation failure silently downgraded to the raw
                // English fallback.
                text: {
                    if (schemaTabBar.count <= 0) {
                        return "";
                    }
                    const names = root.workspaceModel.schemaNames;
                    const index = schemaTabBar.currentIndex >= 0 && schemaTabBar.currentIndex < names.length ? schemaTabBar.currentIndex : 0;
                    return root.tr("workspace-schema-tab-placeholder", {
                        "schemaName": names[index]
                    });
                }
            }
        }
    }
}
