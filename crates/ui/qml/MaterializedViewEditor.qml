pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// Materialized-view structured editor (specs/model-editing/tasks.md task 20).
// Confirm is the only validate/apply decision; cancel does not call it.
Dialog {
    id: root

    required property TranslationBridge translationBridge
    required property EditSessionBridge session

    modal: true
    standardButtons: Dialog.NoButton
    title: {
        root.translationBridge.revision;
        return root.translationBridge.tr("edit-materialized-view-editor-title");
    }

    readonly property var columnIndices: {
        const n = root.session.columnCount;
        const out = [];
        for (let i = 0; i < n; i++)
            out.push(i);
        return out;
    }
    readonly property var dependencyIndices: {
        const n = root.session.dependencyCount;
        const out = [];
        for (let i = 0; i < n; i++)
            out.push(i);
        return out;
    }
    readonly property var indexIndices: {
        const n = root.session.matViewIndexCount;
        const out = [];
        for (let i = 0; i < n; i++)
            out.push(i);
        return out;
    }

    function tr(key, args) {
        root.translationBridge.revision;
        return args === undefined ? root.translationBridge.tr(key) : root.translationBridge.trWithArgs(key, args);
    }

    function diagnosticText(path) {
        root.session.diagnosticsRevision;
        root.translationBridge.revision;
        const key = root.session.diagnosticKey(path);
        if (key.length === 0)
            return "";
        return root.tr(key, root.session.diagnosticArgs(path));
    }

    contentItem: ScrollView {
        clip: true
        implicitWidth: 480
        implicitHeight: 420

        ColumnLayout {
            spacing: 8
            width: 456

            IdentifierField {
                Layout.fillWidth: true
                translationBridge: root.translationBridge
                session: root.session
                fieldPath: "name"
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-comment-label");
                }
            }

            TextField {
                id: commentField

                Layout.fillWidth: true
                text: root.session.comment
                onTextEdited: root.session.comment = commentField.text
            }

            SqlBodyEditor {
                Layout.fillWidth: true
                Layout.preferredHeight: 140
                translationBridge: root.translationBridge
                session: root.session
                fieldPath: "definition"
            }

            CheckBox {
                id: populatedBox

                checked: root.session.populated
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-field-populated-label");
                }
                onToggled: root.session.populated = populatedBox.checked
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-view-columns-heading");
                }
            }

            ListView {
                id: columnsView

                Layout.fillWidth: true
                Layout.preferredHeight: 200
                clip: true
                model: root.columnIndices
                spacing: 12
                delegate: ViewColumnEditor {
                    required property var modelData
                    width: columnsView.width
                    translationBridge: root.translationBridge
                    session: root.session
                    columnIndex: modelData
                }
            }

            RowLayout {
                Button {
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-view-add-column");
                    }
                    onClicked: root.session.addColumn()
                }

                Button {
                    enabled: root.session.columnCount > 0
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-view-remove-column");
                    }
                    onClicked: root.session.removeColumn(root.session.columnCount - 1)
                }
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-view-dependencies-heading");
                }
            }

            ListView {
                id: dependenciesView

                Layout.fillWidth: true
                Layout.preferredHeight: 120
                clip: true
                model: root.dependencyIndices
                spacing: 8
                delegate: ColumnLayout {
                    required property var modelData
                    width: dependenciesView.width
                    spacing: 2

                    Label {
                        text: {
                            root.translationBridge.revision;
                            return root.tr("edit-field-dependency-label");
                        }
                    }

                    TextField {
                        id: dependencyNameField

                        Layout.fillWidth: true
                        text: {
                            root.session.columnsRevision;
                            return root.session.dependencyQualifiedName(modelData);
                        }
                        onTextEdited: root.session.setDependencyQualifiedName(modelData, dependencyNameField.text)
                    }

                    Label {
                        id: dependencyDiagnostic

                        Layout.fillWidth: true
                        visible: dependencyDiagnostic.text.length > 0
                        wrapMode: Text.WordWrap
                        text: root.diagnosticText("dependencies[" + modelData + "]")
                    }

                    CheckBox {
                        id: dependencyExternalBox

                        checked: {
                            root.session.columnsRevision;
                            return root.session.dependencyExternal(modelData);
                        }
                        text: {
                            root.translationBridge.revision;
                            return root.tr("edit-field-dependency-external-label");
                        }
                        onToggled: root.session.setDependencyExternal(modelData, dependencyExternalBox.checked)
                    }
                }
            }

            RowLayout {
                Button {
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-view-add-dependency");
                    }
                    onClicked: root.session.addDependency()
                }

                Button {
                    enabled: root.session.dependencyCount > 0
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-view-remove-dependency");
                    }
                    onClicked: root.session.removeDependency(root.session.dependencyCount - 1)
                }
            }

            Label {
                text: {
                    root.translationBridge.revision;
                    return root.tr("edit-matview-indexes-heading");
                }
            }

            ListView {
                id: indexesView

                Layout.fillWidth: true
                Layout.preferredHeight: 360
                clip: true
                model: root.indexIndices
                spacing: 12
                delegate: MatViewIndexEditor {
                    required property var modelData
                    width: indexesView.width
                    translationBridge: root.translationBridge
                    session: root.session
                    indexIndex: modelData
                }
            }

            RowLayout {
                Button {
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-matview-add-index");
                    }
                    onClicked: root.session.addMatViewIndex()
                }

                Button {
                    enabled: root.session.matViewIndexCount > 0
                    text: {
                        root.translationBridge.revision;
                        return root.tr("edit-matview-remove-index");
                    }
                    onClicked: root.session.removeMatViewIndex(root.session.matViewIndexCount - 1)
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
    }

    footer: DialogButtonBox {
        Button {
            text: {
                root.translationBridge.revision;
                return root.tr("edit-editor-confirm");
            }
            enabled: !root.session.editingLocked
            DialogButtonBox.buttonRole: DialogButtonBox.AcceptRole
            onClicked: {
                if (root.session.confirm())
                    root.accept();
            }
        }

        Button {
            text: {
                root.translationBridge.revision;
                return root.tr("edit-editor-cancel");
            }
            DialogButtonBox.buttonRole: DialogButtonBox.RejectRole
            onClicked: root.reject()
        }
    }
}
