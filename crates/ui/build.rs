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
// `specs/i18n/tasks.md` task 9), the undo-history Edit-menu component
// (`UndoRedoController.qml`, `specs/undo-history/tasks.md` task 6), and the
// workspace shell's own re-hosted Connections dialog and pre-import empty
// state (`ConnectionsDialog.qml`, `WorkspaceEmptyState.qml`,
// `specs/reverse-engineering/tasks.md` task 20), and the import wizard
// (`ImportWizard.qml`, `ImportWizardDialog.qml`, task 21). `qml/main.qml`
// (task 20 of
// `specs/connection-management/tasks.md`, later extended into the workspace
// shell by task 20 of `specs/reverse-engineering/tasks.md`) is the
// application's root document — lowercase, so it is bundled as a plain
// resource rather than registered as a reusable `qmldir` component
// (`QmlModule::qml_file`'s own doc: "If the Qml file starts is uppercase, it
// will be treated as a QML component"). `DiagramCanvas.qml`
// (`specs/diagram-layout/tasks.md` task 19) is this crate's first QML file to
// `import QtQuick.Shapes` (right-angle connector rendering, per
// docs/standards/QT-QML.md's own mandate) — no extra `.qt_module(...)` call
// is needed for it: like `QtQuick.Controls`/`QtQuick.Layouts` before it,
// Shapes is a standard Qt QML plugin the engine resolves via the Qt
// install's own QML import path at both `qmlcachegen` build time and
// runtime, not a C++ library this crate's own generated bridge code links
// against directly (confirmed live: `/usr/lib64/qt6/qml/QtQuick/Shapes` ships
// with this workspace's Qt 6 install).
use cxx_qt_build::{CxxQtBuilder, QmlModule};

fn main() {
    let qml_module = QmlModule::new("PgSchema.ConnectionManagement").qml_files([
        "qml/ConnectionManager.qml",
        "qml/ConnectionList.qml",
        "qml/ConnectionEditorForm.qml",
        "qml/DuplicateConnectionDialog.qml",
        "qml/ConnectPasswordDialog.qml",
        "qml/SettingsDialog.qml",
        "qml/UndoRedoController.qml",
        "qml/ConnectionsDialog.qml",
        "qml/WorkspaceEmptyState.qml",
        "qml/ImportWizard.qml",
        "qml/ImportWizardDialog.qml",
        "qml/SchemaWorkspace.qml",
        "qml/DiagramCanvas.qml",
        "qml/ProjectController.qml",
        "qml/ProjectClosePrompt.qml",
        "qml/ProjectMessageDialog.qml",
        "qml/ProjectYesNoDialog.qml",
        "qml/IdentifierField.qml",
        "qml/TypePicker.qml",
        "qml/ColumnPicker.qml",
        "qml/SqlBodyEditor.qml",
        "qml/TableEditor.qml",
        "qml/ColumnEditor.qml",
        "qml/DeleteImpactDialog.qml",
        "qml/ConstraintEditor.qml",
        "qml/IndexEditor.qml",
        "qml/IndexElementEditor.qml",
        "qml/ViewEditor.qml",
        "qml/ViewColumnEditor.qml",
        "qml/MaterializedViewEditor.qml",
        "qml/MatViewIndexEditor.qml",
        "qml/FunctionEditor.qml",
        "qml/ProcedureEditor.qml",
        "qml/ArgumentEditor.qml",
        "qml/TriggerEditor.qml",
        "qml/SchemaEditor.qml",
        "qml/SequenceEditor.qml",
        "qml/EnumEditor.qml",
        "qml/DomainEditor.qml",
        "qml/DomainCheckEditor.qml",
        "qml/CompositeEditor.qml",
        "qml/CompositeAttributeEditor.qml",
        "qml/ExtensionEditor.qml",
        "qml/PartitionEditor.qml",
        "qml/RlsPolicyEditor.qml",
        "qml/EntityEditorHost.qml",
        "qml/main.qml",
    ]);

    let mut files = vec![
        "src/definitions_model.rs",
        "src/connection_manager.rs",
        "src/i18n_bridge.rs",
        "src/i18n_system_locale.rs",
        "src/undo_bridge.rs",
        "src/import_wizard.rs",
        "src/workspace_model.rs",
        "src/diagram_table_model.rs",
        "src/diagram_connector_model.rs",
        "src/diagram_layout_controller.rs",
        "src/project_bridge.rs",
        "src/qobject_variant.rs",
        "src/edit_session_bridge.rs",
    ];
    // `qml_smoke_probe.rs` (task 11 of `specs/i18n/tasks.md`) + its
    // `qml_test_qobject_variant.rs` FFI helper: a test-only `#[qml_element]`
    // registered in the same `QmlModule` so `crates/ui/tests/
    // i18n_qml_smoke.rs`'s ad hoc test document can instantiate
    // `QmlSmokeProbe` the same way it instantiates `TranslationBridge`.
    // Gated behind the `test-support` Cargo feature (cascade finding F1):
    // `build.rs` runs once per crate-feature-set combination, and Cargo
    // exposes each enabled feature to it as `CARGO_FEATURE_<NAME>` (here,
    // `CARGO_FEATURE_TEST_SUPPORT`) — reading it here is what keeps a
    // normal, feature-less build of this crate (`crates/app`'s own
    // dependency on it) from ever registering `QmlSmokeProbe` with
    // `cxx-qt-build` at all, so it is absent from both the generated C++
    // and the shipped `PgSchema.ConnectionManagement` QML module in a
    // release binary. `Cargo.toml`'s own `[dev-dependencies]` self-reference
    // is the only thing that turns this feature on, and only for this
    // crate's own test targets.
    let test_support = std::env::var_os("CARGO_FEATURE_TEST_SUPPORT").is_some();
    if test_support {
        files.push("src/qml_smoke_probe.rs");
        files.push("src/qml_test_qobject_variant.rs");
    }

    let mut builder = CxxQtBuilder::new_qml_module(qml_module).files(files);
    if test_support {
        // Links Qt::Test (`Qt6Test`) so `qml_test_qobject_variant.h`'s task-6
        // key-injection helpers (`sendUndoShortcut`/`sendRedoShortcut`,
        // `crates/ui/tests/undo_redo_shortcuts_qml.rs`) can call the public,
        // documented `QTest::keyClick` — the same low-level entry point
        // `QtTest`'s own `TestCase.keyClick` QML type uses, exercising Qt's
        // real two-phase key dispatch (`ShortcutOverride`, then the shortcut
        // map, then a plain key event) rather than a hand-rolled
        // approximation of it. Gated the exact same way as
        // `qml_smoke_probe.rs`/`qml_test_qobject_variant.rs` themselves
        // above, so a normal, feature-less build of this crate
        // (`crates/app`'s own dependency on it) never links the QtTest
        // module at all.
        builder = builder.qt_module("Test");
    }

    // Qt 6's own headers (e.g. qchar.h) trip GCC 16's new `-Wsfinae-incomplete`
    // diagnostic when included from the cxx-qt-generated C++ — a warning about
    // Qt's headers, not this crate's code, so it is silenced rather than
    // fixed; `flag_if_supported` keeps this a no-op on compilers that do not
    // recognize the flag (older GCC, Clang, MSVC).
    unsafe {
        builder
            .cc_builder(|cc| {
                cc.flag_if_supported("-Wno-sfinae-incomplete");
            })
            .build();
    }
}
