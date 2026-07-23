pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// The import wizard's actual content (`specs/reverse-engineering/tasks.md`
// task 21, spec.md's own "Schema discovery and selection" / "Progress and
// cancellation" / "Degraded-path handling" FRs): schema selection, progress,
// cancel, and result — over `ImportWizardBridge`
// (`crates/ui/src/import_wizard.rs`). Hosted behind `ImportWizardDialog.qml`,
// the same `Dialog` + lazy `Loader { active: root.visible }` structural
// precedent `ConnectionsDialog.qml` already established for re-hosting a
// multi-step surface into the shell (that file's own module doc has the
// full rationale, including the lazy-Loader-vs-testability tension and its
// operator-ordered fix, `crates/ui/tests/workspace_recovery_warning_qml.rs`)
// — mounting `ImportWizard` behind the same pattern means a fresh instance
// (and a fresh `Component.onCompleted: root.resetWizard()`) is built every
// time the dialog opens, so no separate "reset on reopen" hook is needed.
//
// ## Four steps, one flat `ColumnLayout` per step, switched by `currentStep`
//
// No `StackView` (this crate has no precedent for one, and this flow is
// strictly linear plus a uniform "go back/cancel" — a plain `visible:
// root.currentStep === N` toggle per step, the same declarative-composition
// idiom `main.qml`'s own menu-by-menu structure already uses, is simpler
// and needs no navigation-history machinery this flow never uses): 0
// connection selection, 1 schema selection, 2 progress, 3 result.
//
// ## Every step is closable, and closing never bypasses cancellation
//
// This component intentionally sets no `standardButtons` on the hosting
// `Dialog` (`ImportWizardDialog.qml`) — the *only* way to leave step 1 or 2
// is this component's own "Cancel" button, which always calls
// `cancelDiscoverSchemas`/`cancelImport` first (module doc's own per-step
// button layout: `[Close] ... [Next]` / `[Cancel] ... [Start import]` /
// `[Cancel] ... ` / `[New import] ... [Close]`). Qt Quick Controls'
// `Popup.CloseOnEscape` default is left unchanged: an Escape (or a click
// outside) can still dismiss the dialog directly mid-operation, the same
// residual risk every other in-flight-operation dialog in this crate
// already accepts (`ConnectionsDialog.qml`/`ConnectPasswordDialog.qml`
// guard no differently) — harmless even then, since `ImportWizardBridge`
// is a long-lived instance the composition root owns for the app's whole
// lifetime, not something this `Loader`-managed item's own destruction
// touches: an in-flight operation simply keeps running in the background
// and reports into a `Connections { target: ... }` that no longer exists,
// exactly as safe as `crate::import_wizard_state`'s own "no pre-existing
// model" guarantee already requires regardless of whether any UI is
// watching.
Pane {
    id: root

    required property DefinitionsModel definitionsModel
    required property ConnectionManagerBridge connectionManagerBridge
    required property ImportWizardBridge importWizardBridge
    required property TranslationBridge translationBridge

    signal closeRequested
    signal openConnectionsRequested

    // 0 = choose a connection, 1 = choose schemas, 2 = progress, 3 = result.
    property int currentStep: 0

    property double selectedConnectionId: -1
    // Bumped by `resetWizard()` so the connection list's per-row `enabled:`
    // binding (below) re-evaluates against `connectionManagerBridge.isConnected(...)`'s
    // current, non-`NOTIFY`-backed answer each time this component is
    // (re)built — the same "no live property, re-read on a bumped counter"
    // idiom `TranslationBridge.revision` already establishes throughout
    // this crate's QML, applied here to a different bridge invokable with
    // the identical rationale `ConnectionManager.qml`'s own
    // `secretStorePersistent` doc gives in full.
    property int connectionsRevision: 0

    // How many saved definitions have a *live* session right now -- what
    // step 0's fallback affordance (below) must gate on, not
    // `connectionListView.count` (every *saved* definition, connected or
    // not -- the bug this property exists to fix: a fresh app launch, or
    // any dropped session, leaves saved-but-disconnected rows with nowhere
    // for the user to go). Delegates the actual count to
    // `connectionManagerBridge.connectedDefinitionCount()`
    // (`crates/ui/src/view_model.rs`'s own `ConnectionOpsState::connected_definition_count`)
    // rather than walking `definitionsModel` row by row here -- this
    // crate's own convention keeps such logic in the Rust view-model
    // (docs/standards/TESTING.md: "logic lives in Rust view-models per
    // CXX-QT.md"), the same division of labour every other invokable this
    // file calls already follows. Recomputed on the same
    // `connectionsRevision` bump the per-row `enabled:` binding below
    // already depends on, for the identical reason: the invokable carries
    // no `NOTIFY` signal of its own to bind against directly.
    readonly property int connectedDefinitionsCount: {
        root.connectionsRevision;
        return root.connectionManagerBridge.connectedDefinitionCount();
    }

    // Re-exports the fallback affordance's own resolved `visible:` state
    // (below) as part of this component's public API -- the same
    // `readonly property alias ...Visible: someId.visible` idiom
    // `main.qml`'s own `connectionsDialogVisible`/`importWizardDialogVisible`
    // already establish for exactly this reason: a QML `id` is scoped to
    // the document it is declared in, so nothing outside this file can
    // otherwise observe whether these two elements actually resolved
    // `visible: true` -- `crates/ui/tests/import_wizard_qml.rs`'s own
    // `scenario_step0_fallback` reads these two aliases directly, proving
    // the real, shipped bindings, not merely `connectedDefinitionsCount`'s
    // own computation in isolation.
    readonly property alias step0FallbackMessageVisible: noConnectionsLabel.visible
    readonly property alias step0OpenConnectionsButtonVisible: openConnectionsButton.visible

    property bool discovering: false
    property bool blocked: false
    // Carries whichever i18n key the last discovery/import failure
    // resolved to (`error-import-connection-lost` or
    // `error-session-not-connected` — both already covered by
    // `crate::i18n::error_mapping::all_message_keys`) — shared by step 1's
    // discovery-failure label and step 3's import-failure label, since only
    // one is ever visible at a time.
    property string errorMessageKey: ""

    property int selectedSchemaCount: 0

    property bool importing: false
    readonly property int phasesTotal: 9 // ExtractionPhase's own nine variants (pg_schema_core::reverse_engineering, task 6's own module doc)
    property int phasesCompleted: 0
    // The current in-flight phase's i18n key
    // (`crate::import_wizard_state::extraction_phase_message_key`'s own
    // output) — resolved dynamically via `root.tr(root.currentPhaseKey)`;
    // every value it can take is enumerated in
    // `crates/ui/tests/i18n_completeness_gate.rs` via
    // `ui::import_wizard_state::all_phase_message_keys`.
    property string currentPhaseKey: ""

    // "" | "success" | "cancelled" | "failed"
    property string resultKind: ""
    property int resultSchemaCount: 0
    property int resultExternalReferenceNoticeCount: 0
    property int resultWarningCount: 0

    // A thin interpolation-aware wrapper (i18n task 6's "QML calling
    // convention" forward-obligation note) — every call site in this file
    // reads uniformly as `root.tr(` plus a catalog key, with an optional
    // interpolation `args` object, mirroring `ConnectionEditorForm.qml`'s
    // own identical wrapper.
    function tr(key, args) {
        root.translationBridge.revision;
        return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
    }

    function resetWizard() {
        root.currentStep = 0;
        root.selectedConnectionId = -1;
        root.connectionsRevision += 1;
        root.discovering = false;
        root.blocked = false;
        root.errorMessageKey = "";
        schemaListModel.clear();
        root.selectedSchemaCount = 0;
        root.importing = false;
        root.phasesCompleted = 0;
        root.currentPhaseKey = "";
        root.resultKind = "";
        root.resultSchemaCount = 0;
        root.resultExternalReferenceNoticeCount = 0;
        root.resultWarningCount = 0;
    }

    Component.onCompleted: root.resetWizard()

    function startDiscovery() {
        root.discovering = true;
        root.blocked = false;
        root.errorMessageKey = "";
        root.currentStep = 1;
        root.importWizardBridge.discoverSchemas(root.selectedConnectionId);
    }

    function cancelToConnectionStep() {
        if (root.discovering) {
            root.importWizardBridge.cancelDiscoverSchemas();
        }
        root.discovering = false;
        root.currentStep = 0;
    }

    function recountSelectedSchemas() {
        let count = 0;
        for (let i = 0; i < schemaListModel.count; i++) {
            if (schemaListModel.get(i).checked) {
                count += 1;
            }
        }
        root.selectedSchemaCount = count;
    }

    function startTheImport() {
        let names = [];
        for (let i = 0; i < schemaListModel.count; i++) {
            let entry = schemaListModel.get(i);
            if (entry.checked) {
                names.push(entry.schemaName);
            }
        }
        root.phasesCompleted = 0;
        root.currentPhaseKey = "";
        root.importing = true;
        root.currentStep = 2;
        root.importWizardBridge.startImport(root.selectedConnectionId, names);
    }

    function cancelTheImport() {
        root.importWizardBridge.cancelImport();
        root.importing = false;
        root.resultKind = "cancelled";
        root.currentStep = 3;
    }

    ListModel {
        id: schemaListModel
    }

    Connections {
        target: root.importWizardBridge

        function onSchemasDiscovered(schemas) {
            root.discovering = false;
            schemaListModel.clear();
            for (let i = 0; i < schemas.length; i++) {
                schemaListModel.append({
                    "schemaName": schemas[i],
                    "checked": true
                });
            }
            root.recountSelectedSchemas();
        }

        function onSchemasBlocked() {
            root.discovering = false;
            root.blocked = true;
        }

        function onSchemaDiscoveryFailed(messageKey, detail) {
            root.discovering = false;
            root.errorMessageKey = messageKey;
        }

        function onImportPhaseStarted(phaseKey) {
            root.currentPhaseKey = phaseKey;
        }

        function onImportPhaseCompleted(phaseKey, objectCount) {
            root.currentPhaseKey = phaseKey;
            root.phasesCompleted += 1;
        }

        function onImportSucceeded(schemaCount, externalReferenceNoticeCount, warningCount) {
            root.importing = false;
            root.resultKind = "success";
            root.resultSchemaCount = schemaCount;
            root.resultExternalReferenceNoticeCount = externalReferenceNoticeCount;
            root.resultWarningCount = warningCount;
            root.currentStep = 3;
        }

        function onImportFailed(messageKey, detail) {
            root.importing = false;
            root.resultKind = "failed";
            root.errorMessageKey = messageKey;
            root.currentStep = 3;
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 8

        // --- Step 0: choose a connection --------------------------------
        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 8
            visible: root.currentStep === 0

            Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: root.tr("import-wizard-step-connection-guidance")
            }

            // Gated on `connectedDefinitionsCount`, not `connectionListView.count`:
            // the ordinary case on a fresh app launch (or after any session
            // drops) is saved definitions with zero live connections, and
            // this fallback is exactly the affordance that must stay
            // reachable then -- see `connectedDefinitionsCount`'s own doc.
            Label {
                id: noConnectionsLabel

                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                visible: root.connectedDefinitionsCount === 0
                text: root.tr("import-wizard-no-connections")
            }

            Button {
                id: openConnectionsButton

                visible: root.connectedDefinitionsCount === 0
                text: root.tr("import-wizard-open-connections-button")
                onClicked: root.openConnectionsRequested()
            }

            // Stays visible whenever anything is saved at all, connected or
            // not -- even when every row is disabled, the user can still
            // see what is saved and why each row is unselectable (the
            // per-row `enabled:` binding below).
            ListView {
                id: connectionListView

                Layout.fillWidth: true
                Layout.fillHeight: true
                clip: true
                visible: count > 0
                model: root.definitionsModel

                ScrollBar.vertical: ScrollBar {}

                delegate: ItemDelegate {
                    id: connectionDelegateRoot

                    required property int index
                    required property var model

                    width: connectionListView.width
                    highlighted: connectionDelegateRoot.model.id === root.selectedConnectionId
                    enabled: {
                        root.connectionsRevision;
                        return root.connectionManagerBridge.isConnected(connectionDelegateRoot.model.id);
                    }
                    text: connectionDelegateRoot.model.name + " — " + connectionDelegateRoot.model.host + ":" + connectionDelegateRoot.model.port

                    onClicked: root.selectedConnectionId = connectionDelegateRoot.model.id
                }
            }

            RowLayout {
                Layout.fillWidth: true

                Button {
                    text: root.tr("import-wizard-close-button")
                    onClicked: root.closeRequested()
                }

                Item {
                    Layout.fillWidth: true
                }

                Button {
                    enabled: root.selectedConnectionId >= 0
                    text: root.tr("import-wizard-next-button")
                    onClicked: root.startDiscovery()
                }
            }
        }

        // --- Step 1: choose schemas -------------------------------------
        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 8
            visible: root.currentStep === 1

            BusyIndicator {
                Layout.alignment: Qt.AlignHCenter
                visible: root.discovering
                running: root.discovering
            }

            Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                visible: root.discovering
                text: root.tr("import-wizard-discovering")
            }

            Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                visible: !root.discovering && root.blocked
                text: root.tr("import-wizard-blocked-message")
            }

            Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                visible: !root.discovering && !root.blocked && root.errorMessageKey.length > 0
                text: root.errorMessageKey.length > 0 ? root.tr(root.errorMessageKey) : ""
            }

            ListView {
                id: schemaListView

                Layout.fillWidth: true
                Layout.fillHeight: true
                clip: true
                visible: !root.discovering && !root.blocked && root.errorMessageKey.length === 0
                model: schemaListModel

                ScrollBar.vertical: ScrollBar {}

                delegate: CheckDelegate {
                    id: schemaDelegateRoot

                    required property int index
                    required property var model

                    width: schemaListView.width
                    text: schemaDelegateRoot.model.schemaName
                    checked: schemaDelegateRoot.model.checked

                    onToggled: {
                        schemaListModel.setProperty(schemaDelegateRoot.index, "checked", schemaDelegateRoot.checked);
                        root.recountSelectedSchemas();
                    }
                }
            }

            RowLayout {
                Layout.fillWidth: true

                Button {
                    text: root.tr("import-wizard-cancel-button")
                    onClicked: root.cancelToConnectionStep()
                }

                Item {
                    Layout.fillWidth: true
                }

                Button {
                    visible: !root.blocked && root.errorMessageKey.length === 0
                    enabled: root.selectedSchemaCount > 0
                    text: root.tr("import-wizard-start-button")
                    onClicked: root.startTheImport()
                }
            }
        }

        // --- Step 2: progress -------------------------------------------
        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 8
            visible: root.currentStep === 2

            Label {
                font.bold: true
                text: root.tr("import-wizard-step-progress-title")
            }

            ProgressBar {
                Layout.fillWidth: true
                from: 0
                to: root.phasesTotal
                value: root.phasesCompleted
            }

            Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: root.currentPhaseKey.length > 0 ? root.tr(root.currentPhaseKey) : root.tr("import-wizard-preparing")
            }

            Item {
                Layout.fillHeight: true
            }

            RowLayout {
                Layout.fillWidth: true

                Item {
                    Layout.fillWidth: true
                }

                Button {
                    text: root.tr("import-wizard-cancel-button")
                    onClicked: root.cancelTheImport()
                }
            }
        }

        // --- Step 3: result -----------------------------------------------
        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 8
            visible: root.currentStep === 3

            Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                visible: root.resultKind === "success"
                text: root.tr("import-wizard-succeeded", {
                    "schemaCount": root.resultSchemaCount
                })
            }

            Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                visible: root.resultKind === "success" && root.resultExternalReferenceNoticeCount > 0
                text: root.tr("import-wizard-external-notices", {
                    "noticeCount": root.resultExternalReferenceNoticeCount
                })
            }

            Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                visible: root.resultKind === "success" && root.resultWarningCount > 0
                text: root.tr("import-wizard-warnings", {
                    "warningCount": root.resultWarningCount
                })
            }

            Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                visible: root.resultKind === "cancelled"
                text: root.tr("import-wizard-cancelled")
            }

            Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                visible: root.resultKind === "failed"
                text: root.errorMessageKey.length > 0 ? root.tr(root.errorMessageKey) : ""
            }

            Item {
                Layout.fillHeight: true
            }

            RowLayout {
                Layout.fillWidth: true

                Button {
                    text: root.tr("import-wizard-new-import-button")
                    onClicked: root.resetWizard()
                }

                Item {
                    Layout.fillWidth: true
                }

                Button {
                    text: root.tr("import-wizard-close-button")
                    onClicked: root.closeRequested()
                }
            }
        }
    }
}
