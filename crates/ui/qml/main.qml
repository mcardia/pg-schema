import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

// The application's root QML document (`specs/connection-management/tasks.md`
// task 20): the one file `crates/app`'s `main()` loads via
// `QQmlApplicationEngine::load()`. `ConnectionManager.qml` (task 18) is a
// `Pane`, not a `Window` — nothing shows on screen without a window wrapping
// it, which is this file's only job.
//
// `definitionsModel`/`connectionManagerBridge` are `required property`
// exactly as `ConnectionManager.qml` declares them: the composition root
// constructs and `configure`s both `#[qml_element]` instances in Rust (they
// need the concrete `adapter-*` ports injected, which this crate never links
// — see `crate`'s own module doc), then supplies them here via
// `QQmlApplicationEngine::set_initial_properties` *before* `load()` runs
// (docs/standards/CXX-QT.md's "Application entry" recipe; Qt's own
// mechanism for satisfying a root component's required properties from
// outside QML). Lowercase file name, deliberately not PascalCase
// (docs/standards/QT-QML.md's naming convention names PascalCase for
// reusable *components*): this file is the application entry point, never
// imported by another `.qml` file, matching the upstream CXX-Qt
// getting-started example's own `main.qml` convention.
ApplicationWindow {
    id: appWindow

    required property DefinitionsModel definitionsModel
    required property ConnectionManagerBridge connectionManagerBridge

    visible: true
    width: 1024
    height: 720
    title: "pg-schema"

    ConnectionManager {
        anchors.fill: parent
        definitionsModel: appWindow.definitionsModel
        connectionManagerBridge: appWindow.connectionManagerBridge
    }
}
