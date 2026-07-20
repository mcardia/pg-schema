// Tiny C++ helper `crates/ui/tests/i18n_qml_smoke.rs` needs and neither
// `cxx-qt` nor `cxx-qt-lib` provides out of the box: wrapping an
// already-constructed `QObject*` in a `QVariant` so it can be handed to
// `QQmlApplicationEngine::setInitialProperties` before `load_data()` runs —
// the exact same need, and the exact same shape, as
// `crates/app/src/qobject_variant.h`'s own `qobjectToQVariant` (that
// header's own comment has the full rationale: `QVariant::fromValue<QObject*>`
// resolves the QML-visible dynamic type via the object's own meta-object).
// Duplicated here rather than shared across the crate boundary: `crates/ui`
// cannot depend on the binary crate `crates/app`, and this is a two-line
// inline function, cheaper to duplicate than to invent a shared crate for
// (KISS) — `crates/ui/src/i18n_system_locale.h`'s own module doc makes the
// identical "duplicated ... rather than shared across the crate boundary"
// call for an unrelated pair of small helpers. Kept in its own bridge file
// (`qml_test_qobject_variant.rs`), separate from `qml_smoke_probe.rs`'s own
// `#[qobject] type QmlSmokeProbe` bridge: `cxx-qt` rejects a manual
// `type QObject = cxx_qt::QObject;` declaration living in the same bridge
// module as an `extern "RustQt"` `#[qobject]` type with no explicit
// `#[base = ...]` — verified empirically ("the type `QObject` is defined
// multiple times"), since that macro already generates its own internal
// `QObject` binding for such a type.
#pragma once

#include <QtCore/QObject>
#include <QtCore/QVariant>

namespace pgschema_ui {

inline QVariant
qobjectToQVariant(QObject &obj)
{
  return QVariant::fromValue(&obj);
}

} // namespace pgschema_ui
