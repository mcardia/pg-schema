pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Delete-impact dialog (C3 deleteImpactDialog, specs/model-editing/tasks.md
// task 18). The edit-session bridge populates dependents and informational
// externals from `analyze`. Confirm calls `confirmDelete` (apply Delete);
// cancel does not. Schema delete lists the schema's occupants.
Dialog {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session

    modal: true
    standardButtons: Dialog.NoButton
    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr("edit-delete-impact-title");
    }

    function tr(key) {
        root.translationBridge.revision;
        return root.translationBridge.tr(key);
    }

    function kindLabel(kind) {
        switch (kind) {
        case "schema":
            return root.tr("edit-entity-kind-schema");
        case "table":
            return root.tr("edit-entity-kind-table");
        case "column":
            return root.tr("edit-entity-kind-column");
        case "constraint":
            return root.tr("edit-entity-kind-constraint");
        case "index":
            return root.tr("edit-entity-kind-index");
        case "view":
            return root.tr("edit-entity-kind-view");
        case "materializedView":
            return root.tr("edit-entity-kind-materialized-view");
        case "function":
            return root.tr("edit-entity-kind-function");
        case "procedure":
            return root.tr("edit-entity-kind-procedure");
        case "trigger":
            return root.tr("edit-entity-kind-trigger");
        case "sequence":
            return root.tr("edit-entity-kind-sequence");
        case "enum":
            return root.tr("edit-entity-kind-enum");
        case "domain":
            return root.tr("edit-entity-kind-domain");
        case "composite":
            return root.tr("edit-entity-kind-composite");
        case "extension":
            return root.tr("edit-entity-kind-extension");
        case "partition":
            return root.tr("edit-entity-kind-partition");
        case "rlsPolicy":
            return root.tr("edit-entity-kind-rls-policy");
        default:
            return kind;
        }
    }

    contentItem: ColumnLayout {
        spacing: 8

        Label {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            text: {
                root.translationBridge.revision;
                return root.tr("edit-delete-impact-dependents-heading");
            }
        }

        ListView {
            id: dependentsView

            Layout.fillWidth: true
            Layout.preferredHeight: 120
            clip: true
            model: root.session.dependentNames
            delegate: Label {
                required property int index
                required property string modelData
                width: dependentsView.width
                wrapMode: Text.WordWrap
                text: {
                    root.translationBridge.revision;
                    root.session.diagnosticsRevision;
                    const kind = root.session.dependentKinds[index] || "";
                    return modelData + " — " + root.kindLabel(kind);
                }
            }
        }

        Label {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            text: {
                root.translationBridge.revision;
                return root.tr("edit-delete-impact-external-heading");
            }
        }

        Label {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            text: {
                root.translationBridge.revision;
                return root.tr("edit-delete-impact-external-note");
            }
        }

        ListView {
            id: externalsView

            Layout.fillWidth: true
            Layout.preferredHeight: 80
            clip: true
            model: root.session.externalNames
            delegate: Label {
                required property int index
                required property string modelData
                width: externalsView.width
                wrapMode: Text.WordWrap
                text: {
                    root.translationBridge.revision;
                    root.session.diagnosticsRevision;
                    const kind = root.session.externalKinds[index] || "";
                    return modelData + " — " + root.kindLabel(kind);
                }
            }
        }

        Label {
            id: applyErrorLabel

            Layout.fillWidth: true
            visible: applyErrorLabel.text.length > 0
            wrapMode: Text.WordWrap
            text: {
                root.session.diagnosticsRevision;
                root.translationBridge.revision;
                const key = root.session.applyErrorKey;
                if (key.length === 0)
                    return "";
                return root.tr(key);
            }
        }
    }

    footer: DialogButtonBox {
        Button {
            text: {
                root.translationBridge.revision;
                return root.tr("edit-delete-confirm");
            }
            enabled: !root.session.editingLocked
            DialogButtonBox.buttonRole: DialogButtonBox.AcceptRole
            onClicked: {
                if (root.session.confirmDelete())
                    root.accept();
            }
        }

        Button {
            text: {
                root.translationBridge.revision;
                return root.tr("edit-delete-cancel");
            }
            DialogButtonBox.buttonRole: DialogButtonBox.RejectRole
            onClicked: root.reject()
        }
    }
}
