pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

// Mounts every structured editor plus the delete-impact dialog
// (`specs/model-editing/tasks.md` task 22). QML never validates; Confirm
// on each editor is the only validate/apply. Cancel does not call it.
Item {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session
    property var workspaceModel

    readonly property alias schemaEditor: schemaEditor
    readonly property alias tableEditor: tableEditor
    readonly property alias constraintEditor: constraintEditor
    readonly property alias indexEditor: indexEditor
    readonly property alias viewEditor: viewEditor
    readonly property alias materializedViewEditor: materializedViewEditor
    readonly property alias functionEditor: functionEditor
    readonly property alias procedureEditor: procedureEditor
    readonly property alias triggerEditor: triggerEditor
    readonly property alias sequenceEditor: sequenceEditor
    readonly property alias enumEditor: enumEditor
    readonly property alias domainEditor: domainEditor
    readonly property alias compositeEditor: compositeEditor
    readonly property alias extensionEditor: extensionEditor
    readonly property alias partitionEditor: partitionEditor
    readonly property alias rlsPolicyEditor: rlsPolicyEditor
    readonly property alias deleteImpactDialog: deleteImpactDialog
    readonly property alias needSchemaDialog: needSchemaDialog

    function tr(key, args) {
        root.translationBridge.revision;
        return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
    }

    function hasSchema() {
        return root.workspaceModel && root.workspaceModel.schemaNames.length > 0;
    }

    function openCreate(kind, schema, table) {
        if (root.workspaceModel && root.workspaceModel.editingLocked)
            return;
        if (kind !== "schema" && kind !== "extension" && !root.hasSchema()) {
            needSchemaDialog.open();
            return;
        }
        let loaded = true;
        switch (kind) {
        case "schema":
            root.session.loadCreateSchema();
            schemaEditor.open();
            return;
        case "table":
            loaded = root.session.loadCreateTable(schema);
            if (loaded)
                tableEditor.open();
            return;
        case "column":
            loaded = root.session.loadTable(schema, table);
            if (loaded) {
                root.session.addColumn();
                tableEditor.open();
            }
            return;
        case "constraint":
            loaded = root.session.loadCreateConstraint(schema, table);
            if (loaded)
                constraintEditor.open();
            return;
        case "index":
            loaded = root.session.loadCreateIndex(schema, table);
            if (loaded)
                indexEditor.open();
            return;
        case "view":
            loaded = root.session.loadCreateView(schema);
            if (loaded)
                viewEditor.open();
            return;
        case "materializedView":
            loaded = root.session.loadCreateMaterializedView(schema);
            if (loaded)
                materializedViewEditor.open();
            return;
        case "function":
            loaded = root.session.loadCreateFunction(schema);
            if (loaded)
                functionEditor.open();
            return;
        case "procedure":
            loaded = root.session.loadCreateProcedure(schema);
            if (loaded)
                procedureEditor.open();
            return;
        case "trigger":
            loaded = root.session.loadCreateTrigger(schema, table);
            if (loaded)
                triggerEditor.open();
            return;
        case "sequence":
            loaded = root.session.loadCreateSequence(schema);
            if (loaded)
                sequenceEditor.open();
            return;
        case "enum":
            loaded = root.session.loadCreateEnum(schema);
            if (loaded)
                enumEditor.open();
            return;
        case "domain":
            loaded = root.session.loadCreateDomain(schema);
            if (loaded)
                domainEditor.open();
            return;
        case "composite":
            loaded = root.session.loadCreateComposite(schema);
            if (loaded)
                compositeEditor.open();
            return;
        case "extension":
            root.session.loadCreateExtension();
            extensionEditor.open();
            return;
        case "partition":
            loaded = root.session.loadCreatePartition(schema, table);
            if (loaded)
                partitionEditor.open();
            return;
        case "rlsPolicy":
            loaded = root.session.loadCreateRlsPolicy(schema, table);
            if (loaded)
                rlsPolicyEditor.open();
            return;
        }
    }

    function openEdit(kind, schema, name, table) {
        if (root.workspaceModel && root.workspaceModel.editingLocked)
            return;
        let loaded = false;
        switch (kind) {
        case "schema":
            loaded = root.session.loadSchema(name);
            if (loaded)
                schemaEditor.open();
            return;
        case "table":
            loaded = root.session.loadTable(schema, name);
            if (loaded)
                tableEditor.open();
            return;
        case "constraint":
            loaded = root.session.loadConstraint(schema, table, name);
            if (loaded)
                constraintEditor.open();
            return;
        case "index":
            loaded = root.session.loadIndex(schema, table, name);
            if (loaded)
                indexEditor.open();
            return;
        case "view":
            loaded = root.session.loadView(schema, name);
            if (loaded)
                viewEditor.open();
            return;
        case "materializedView":
            loaded = root.session.loadMaterializedView(schema, name);
            if (loaded)
                materializedViewEditor.open();
            return;
        case "function":
            loaded = root.session.loadFunction(schema, name);
            if (loaded)
                functionEditor.open();
            return;
        case "procedure":
            loaded = root.session.loadProcedure(schema, name);
            if (loaded)
                procedureEditor.open();
            return;
        case "trigger":
            loaded = root.session.loadTrigger(schema, table, name);
            if (loaded)
                triggerEditor.open();
            return;
        case "sequence":
            loaded = root.session.loadSequence(schema, name);
            if (loaded)
                sequenceEditor.open();
            return;
        case "enum":
            loaded = root.session.loadEnum(schema, name);
            if (loaded)
                enumEditor.open();
            return;
        case "domain":
            loaded = root.session.loadDomain(schema, name);
            if (loaded)
                domainEditor.open();
            return;
        case "composite":
            loaded = root.session.loadComposite(schema, name);
            if (loaded)
                compositeEditor.open();
            return;
        case "extension":
            loaded = root.session.loadExtension(name);
            if (loaded)
                extensionEditor.open();
            return;
        case "partition":
            loaded = root.session.loadPartition(schema, table, name);
            if (loaded)
                partitionEditor.open();
            return;
        case "rlsPolicy":
            loaded = root.session.loadRlsPolicy(schema, table, name);
            if (loaded)
                rlsPolicyEditor.open();
            return;
        }
    }

    function openDiagramEdit(schema, name) {
        if (root.workspaceModel && root.workspaceModel.editingLocked)
            return;
        if (root.session.loadTable(schema, name)) {
            tableEditor.open();
            return;
        }
        if (root.session.loadView(schema, name)) {
            viewEditor.open();
            return;
        }
        if (root.session.loadMaterializedView(schema, name)) {
            materializedViewEditor.open();
        }
    }

    function openDelete(kind, schema, name, table) {
        if (root.workspaceModel && root.workspaceModel.editingLocked)
            return;
        if (root.session.analyzeDelete(kind, schema, name, table === undefined ? "" : table))
            deleteImpactDialog.open();
    }

    function openDiagramDelete(schema, name) {
        if (root.workspaceModel && root.workspaceModel.editingLocked)
            return;
        if (root.session.analyzeDelete("table", schema, name, "")) {
            deleteImpactDialog.open();
            return;
        }
        if (root.session.analyzeDelete("view", schema, name, "")) {
            deleteImpactDialog.open();
            return;
        }
        if (root.session.analyzeDelete("materializedView", schema, name, ""))
            deleteImpactDialog.open();
    }

    function closeOpenEditors() {
        schemaEditor.reject();
        tableEditor.reject();
        constraintEditor.reject();
        indexEditor.reject();
        viewEditor.reject();
        materializedViewEditor.reject();
        functionEditor.reject();
        procedureEditor.reject();
        triggerEditor.reject();
        sequenceEditor.reject();
        enumEditor.reject();
        domainEditor.reject();
        compositeEditor.reject();
        extensionEditor.reject();
        partitionEditor.reject();
        rlsPolicyEditor.reject();
        deleteImpactDialog.reject();
        needSchemaDialog.reject();
    }

    SchemaEditor {
        id: schemaEditor
        translationBridge: root.translationBridge
        session: root.session
    }
    TableEditor {
        id: tableEditor
        translationBridge: root.translationBridge
        session: root.session
    }
    ConstraintEditor {
        id: constraintEditor
        translationBridge: root.translationBridge
        session: root.session
    }
    IndexEditor {
        id: indexEditor
        translationBridge: root.translationBridge
        session: root.session
    }
    ViewEditor {
        id: viewEditor
        translationBridge: root.translationBridge
        session: root.session
    }
    MaterializedViewEditor {
        id: materializedViewEditor
        translationBridge: root.translationBridge
        session: root.session
    }
    FunctionEditor {
        id: functionEditor
        translationBridge: root.translationBridge
        session: root.session
    }
    ProcedureEditor {
        id: procedureEditor
        translationBridge: root.translationBridge
        session: root.session
    }
    TriggerEditor {
        id: triggerEditor
        translationBridge: root.translationBridge
        session: root.session
    }
    SequenceEditor {
        id: sequenceEditor
        translationBridge: root.translationBridge
        session: root.session
    }
    EnumEditor {
        id: enumEditor
        translationBridge: root.translationBridge
        session: root.session
    }
    DomainEditor {
        id: domainEditor
        translationBridge: root.translationBridge
        session: root.session
    }
    CompositeEditor {
        id: compositeEditor
        translationBridge: root.translationBridge
        session: root.session
    }
    ExtensionEditor {
        id: extensionEditor
        translationBridge: root.translationBridge
        session: root.session
    }
    PartitionEditor {
        id: partitionEditor
        translationBridge: root.translationBridge
        session: root.session
    }
    RlsPolicyEditor {
        id: rlsPolicyEditor
        translationBridge: root.translationBridge
        session: root.session
    }
    DeleteImpactDialog {
        id: deleteImpactDialog
        translationBridge: root.translationBridge
        session: root.session
    }
    Dialog {
        id: needSchemaDialog

        modal: true
        standardButtons: Dialog.NoButton
        title: {
            root.translationBridge.revision;
            return needSchemaDialog.tr("edit-need-schema-title");
        }

        function tr(key, args) {
            root.translationBridge.revision;
            return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
        }

        Label {
            wrapMode: Text.WordWrap
            text: {
                root.translationBridge.revision;
                return needSchemaDialog.tr("edit-need-schema-message");
            }
        }

        footer: DialogButtonBox {
            Button {
                text: {
                    root.translationBridge.revision;
                    return needSchemaDialog.tr("edit-need-schema-confirm");
                }
                DialogButtonBox.buttonRole: DialogButtonBox.AcceptRole
                onClicked: needSchemaDialog.accept()
            }
            Button {
                text: {
                    root.translationBridge.revision;
                    return needSchemaDialog.tr("edit-editor-cancel");
                }
                DialogButtonBox.buttonRole: DialogButtonBox.RejectRole
                onClicked: needSchemaDialog.reject()
            }
        }

        onAccepted: root.openCreate("schema", "", "")
    }

    Dialog {
        id: targetMissingNotice

        modal: true
        standardButtons: Dialog.Ok
        title: {
            root.translationBridge.revision;
            return targetMissingNotice.tr("edit-editor-target-missing-title");
        }

        function tr(key) {
            root.translationBridge.revision;
            return root.translationBridge.tr(key);
        }

        Label {
            wrapMode: Text.WordWrap
            text: {
                root.translationBridge.revision;
                return targetMissingNotice.tr("edit-editor-target-missing-message");
            }
        }
    }

    Connections {
        target: root.session

        function onEditorDismissedChanged() {
            if (!root.session.editorDismissed)
                return;
            root.closeOpenEditors();
            targetMissingNotice.open();
        }
    }
}
