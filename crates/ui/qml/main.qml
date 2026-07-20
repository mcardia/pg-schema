import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import PgSchema.ConnectionManagement 1.0

// The application's root QML document (`specs/connection-management/tasks.md`
// task 20): the one file `crates/app`'s `main()` loads via
// `QQmlApplicationEngine::load()`. `ConnectionManager.qml` (task 18) is a
// `Pane`, not a `Window` — nothing shows on screen without a window wrapping
// it, which is this file's only job.
//
// `definitionsModel`/`connectionManagerBridge`/`translationBridge` are
// `required property` exactly as the components below declare them: the
// composition root constructs and `configure`s every `#[qml_element]`
// instance in Rust (they need the concrete `adapter-*` ports injected, which
// this crate never links — see `crate`'s own module doc), then supplies them
// here via `QQmlApplicationEngine::set_initial_properties` *before* `load()`
// runs (docs/standards/CXX-QT.md's "Application entry" recipe; Qt's own
// mechanism for satisfying a root component's required properties from
// outside QML). Lowercase file name, deliberately not PascalCase
// (docs/standards/QT-QML.md's naming convention names PascalCase for
// reusable *components*): this file is the application entry point, never
// imported by another `.qml` file, matching the upstream CXX-Qt
// getting-started example's own `main.qml` convention.
//
// `header`'s settings button (i18n task 9, `specs/i18n/tasks.md`) is this
// app's only entry point into `SettingsDialog.qml` today — the settings
// dialog itself is created by this feature; theming later extends the same
// dialog with its own control, per plan.md.
ApplicationWindow {
    id: appWindow

    required property DefinitionsModel definitionsModel
    required property ConnectionManagerBridge connectionManagerBridge
    required property TranslationBridge translationBridge

    visible: true
    width: 1024
    height: 720
    title: {
        appWindow.translationBridge.revision;
        return appWindow.translationBridge.tr("app-window-title");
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

    ConnectionManager {
        anchors.fill: parent
        definitionsModel: appWindow.definitionsModel
        connectionManagerBridge: appWindow.connectionManagerBridge
        translationBridge: appWindow.translationBridge
    }

    SettingsDialog {
        id: settingsDialog

        translationBridge: appWindow.translationBridge
    }
}
