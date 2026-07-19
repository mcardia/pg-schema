// Runs cxx-qt's C++ code generator over this crate's `#[cxx_qt::bridge]`
// modules and compiles/links the result against Qt (docs/standards/CXX-QT.md;
// no CMake — a plain Cargo build, per the `cargo_without_cmake` pattern in the
// upstream cxx-qt examples, since `crates/app` (task 20) links this crate as
// an ordinary Rust dependency rather than through a C++ executable).
//
// `QmlModule::new(...)` registers the module URI every `#[qml_element]` type
// in this crate belongs to; no `.qml_file(...)` calls yet since this task
// owns the bridge only — the QML surfaces land in tasks 18/19, and will be
// added to this module once they exist. `CxxQtBuilder::new_qml_module`
// already links the Qt "Qml" module; `QAbstractListModel` (the definitions
// list model's base) lives in Qt "Core", linked unconditionally, so no
// further `.qt_module(...)` call is needed here.
use cxx_qt_build::{CxxQtBuilder, QmlModule};

fn main() {
    CxxQtBuilder::new_qml_module(QmlModule::new("PgSchema.ConnectionManagement"))
        .files(["src/definitions_model.rs", "src/connection_manager.rs"])
        .build();
}
