// Tiny C++ helper this crate's own production `#[qml_element]` bridges need
// and neither `cxx-qt` nor `cxx-qt-lib` provides out of the box: wrapping an
// already-constructed, already-`configure`d `QObject*` in a `QVariant` so it
// can be handed to QML as an ordinary property value at runtime — the exact
// same need, and the exact same shape, as `crates/app/src/qobject_variant.h`'s
// own `qobjectToQVariant` (that header's own comment has the full rationale:
// `QVariant::fromValue<QObject*>` resolves the QML-visible dynamic type via
// the object's own meta-object). Duplicated here rather than shared across
// the crate boundary: `crates/ui` cannot depend on the binary crate
// `crates/app`, and this is a two-line inline function, cheaper to duplicate
// than to invent a shared crate for (KISS) — `crates/ui/src/i18n_system_locale.h`'s
// own module doc makes the identical "duplicated ... rather than shared
// across the crate boundary" call for an unrelated pair of small helpers.
//
// Not the same file as `qml_test_qobject_variant.h`: that one is registered
// with `cxx-qt-build` only under this crate's own `test-support` Cargo
// feature (`crates/ui/build.rs`), so it does not exist at all in a normal,
// feature-less build of this crate — the shape every real, shipped consumer
// (`crates/app`'s composition root, `ui::workspace_model::qobject::WorkspaceModel`'s
// own diagram-tab invokables, `specs/diagram-layout/tasks.md` task 24) needs
// unconditionally present. Same shape, same rationale, registered
// unconditionally instead.
//
// Deliberately its own namespace (`pgschema_ui_variant`), not
// `pgschema_ui`: this crate's own test binaries link both this file and
// `qml_test_qobject_variant.h` together (the `test-support` feature that
// registers the latter is on for every `crates/ui/tests/*.rs` target) — an
// identically-named `pgschema_ui::qobjectToQVariant` free function declared
// in two separate `cxx-qt`-bridged headers produces two separately
// `cxx`-generated FFI glue symbols with the *same* mangled name
// (`pgschema_ui$cxxbridge1$...$qobjectToQVariant`), which `mold` then
// rejects as a duplicate symbol at link time — confirmed live, this file
// originally reused the `pgschema_ui` namespace and every `cargo test -p ui`
// target failed to link with exactly that error. A distinct namespace here
// sidesteps it entirely; no other change was needed once the collision was
// understood (the two `inline` C++ function *bodies* themselves are
// harmless to duplicate across translation units — it is `cxx`'s own
// generated extern "C" glue, not the inline function, that collided).
//
// ## `qobjectToQVariantCppOwned`: why this file needs a *second* function
// ## `crates/app/src/qobject_variant.h`'s own `qobjectToQVariant` never did
//
// Confirmed live, via a real crash (`gdb` backtrace through a double-free
// inside `~DiagramLayoutController()`, triggered by
// `ui::workspace_model::qobject::WorkspaceModel::diagram_layout_controller_for`'s
// own first real QML-engine-driven test): a `QObject*` with **no C++
// parent**, returned from an ordinary `Q_INVOKABLE` method (a `WorkspaceModel`
// invokable such as `diagramLayoutControllerFor`, wrapped in the `QVariant`
// `qobjectToQVariant` below produces), does *not* automatically receive the
// `QQmlEngine::CppOwnership` that `crates/app/src/qobject_variant.h`'s own
// identical-looking `qobjectToQVariant` gets away with for a *completely
// different* reason: that one is only ever used with
// `QQmlApplicationEngine::set_initial_properties`, which Qt's own
// documented ownership rule already exempts (an object handed to QML via
// `set_initial_properties`/`setContextProperty` defaults to `CppOwnership`
// regardless of parentage). An object merely *returned from an invokable
// call*, by contrast, defaults to `QQmlEngine::JavaScriptOwnership` when it
// has no parent — Qt's own documented heuristic for "this looks like a
// value QML itself is expected to manage the lifetime of." `WorkspaceModel`'s
// own `DiagramLayoutController`/`DiagramTableModel`/`DiagramConnectorModel`
// instances are deliberately parent-less (owned by `cxx::UniquePtr` fields
// on the Rust side, `ui::workspace_model::DiagramTabResources`) and reached
// by QML exactly this way (`qml/SchemaWorkspace.qml`'s own per-tab
// `Loader`, calling `workspaceModel.diagramLayoutControllerFor(index)`) —
// so without this fix, QML's own garbage collector would eventually delete
// the *same* C++ object the Rust side's own `UniquePtr` still believes it
// owns and will delete again later: a genuine double-free, not a
// theoretical one (this is exactly the crash `gdb`'s own backtrace showed,
// inside `WorkspaceModel`'s own destructor, tearing down an already-freed
// `DiagramLayoutController`).
//
// `qobjectToQVariantCppOwned` closes this by calling
// `QQmlEngine::setObjectOwnership(&obj, QQmlEngine::CppOwnership)`
// explicitly, before wrapping — every one of `WorkspaceModel`'s own
// diagram-tab invokables (`diagramLayoutControllerFor`/`diagramTableModelFor`/
// `diagramConnectorModelFor`) uses this variant, never the plain
// `qobjectToQVariant` above, specifically because their own return value
// crosses this exact "returned from an invokable, no parent" ownership
// boundary that `set_initial_properties`'s own callers never do.
#pragma once

#include <QtCore/QObject>
#include <QtCore/QVariant>
#include <QtQml/QQmlEngine>

namespace pgschema_ui_variant {

inline QVariant
qobjectToQVariant(QObject &obj)
{
  return QVariant::fromValue(&obj);
}

// See this file's own "qobjectToQVariantCppOwned" doc section above: use
// this, not the plain `qobjectToQVariant` above, for any `QObject` handed
// back as the *return value* of a `Q_INVOKABLE` method, whenever ownership
// of that object stays with the Rust/C++ side (never QML/JavaScript).
inline QVariant
qobjectToQVariantCppOwned(QObject &obj)
{
  QQmlEngine::setObjectOwnership(&obj, QQmlEngine::CppOwnership);
  return QVariant::fromValue(&obj);
}

} // namespace pgschema_ui_variant
