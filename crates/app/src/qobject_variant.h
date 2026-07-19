// Tiny C++ helper the composition root (`main.rs`) needs and neither
// `cxx-qt` nor `cxx-qt-lib` provides out of the box: wrapping an
// already-constructed `QObject*` in a `QVariant` so it can be handed to
// `QQmlApplicationEngine::setInitialProperties` before `load()` runs
// (docs/standards/CXX-QT.md's "Application entry" recipe, extended by this
// one FFI primitive). `QVariant::fromValue<QObject*>` is standard Qt: the
// QML engine resolves the *actual* dynamic type behind the pointer (via the
// object's own meta-object, exactly as it would for a normally-constructed
// child object) when assigning it to a `required property` declared as a
// specific `#[qml_element]` subclass such as `DefinitionsModel` or
// `ConnectionManagerBridge` — this helper itself is generic over any
// `QObject`, never needs to know the concrete subclass.
#pragma once

#include <QtCore/QObject>
#include <QtCore/QVariant>

namespace pgschema_app {

inline QVariant
qobjectToQVariant(QObject &obj)
{
  return QVariant::fromValue(&obj);
}

} // namespace pgschema_app
