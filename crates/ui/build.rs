// Runs cxx-qt's C++ code generator over this crate's `#[cxx_qt::bridge]`
// modules and compiles/links the result against Qt (docs/standards/CXX-QT.md;
// no CMake — a plain Cargo build, per the `cargo_without_cmake` pattern in the
// upstream cxx-qt examples, since `crates/app` (task 20) links this crate as
// an ordinary Rust dependency rather than through a C++ executable).
//
// `QmlModule::new(...)` registers the module URI every `#[qml_element]` type
// in this crate belongs to. `CxxQtBuilder::new_qml_module` already links the
// Qt "Qml" module; `QAbstractListModel` (the definitions list model's base)
// lives in Qt "Core", linked unconditionally, so no further `.qt_module(...)`
// call is needed here.
//
// `.qml_files(...)` registers this task's connection-manager surface (list +
// editor form, `specs/connection-management/tasks.md` task 18) with the Qt
// Resource System, ahead-of-time compiled via `qmlcachegen` — task 19's
// test-connection/connect surface (`ConnectPasswordDialog.qml`) lands in this
// same list, and so does the i18n settings dialog (`SettingsDialog.qml`,
// `specs/i18n/tasks.md` task 9). `qml/main.qml` (task 20) is the application's
// root document — lowercase, so it is bundled as a plain resource rather than
// registered as a reusable `qmldir` component (`QmlModule::qml_file`'s own
// doc: "If the Qml file starts is uppercase, it will be treated as a QML
// component").
use cxx_qt_build::{CxxQtBuilder, QmlModule};

fn main() {
    let qml_module = QmlModule::new("PgSchema.ConnectionManagement").qml_files([
        "qml/ConnectionManager.qml",
        "qml/ConnectionList.qml",
        "qml/ConnectionEditorForm.qml",
        "qml/DuplicateConnectionDialog.qml",
        "qml/ConnectPasswordDialog.qml",
        "qml/SettingsDialog.qml",
        "qml/main.qml",
    ]);
    // Qt 6's own headers (e.g. qchar.h) trip GCC 16's new `-Wsfinae-incomplete`
    // diagnostic when included from the cxx-qt-generated C++ — a warning about
    // Qt's headers, not this crate's code, so it is silenced rather than
    // fixed; `flag_if_supported` keeps this a no-op on compilers that do not
    // recognize the flag (older GCC, Clang, MSVC).
    unsafe {
        CxxQtBuilder::new_qml_module(qml_module)
            .files([
                "src/definitions_model.rs",
                "src/connection_manager.rs",
                "src/i18n_bridge.rs",
                "src/i18n_system_locale.rs",
            ])
            .cc_builder(|cc| {
                cc.flag_if_supported("-Wno-sfinae-incomplete");
            })
            .build();
    }
}
