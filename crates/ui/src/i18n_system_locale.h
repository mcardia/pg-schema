// Tiny C++ helper this crate's language-selector seam needs and neither
// `cxx-qt` nor `cxx-qt-lib` 0.9.1 provides out of the box (no `QLocale`
// binding shipped in that version -- verified: no `qlocale*` file anywhere
// under `cxx-qt-lib`'s own `src`/`include` trees). Mirrors
// `crates/app/src/qobject_variant.h`'s own "one FFI primitive, `#pragma
// once` inline function, own namespace" shape exactly.
#pragma once

#include <QtCore/QLocale>
#include <QtCore/QString>

namespace pgschema_ui {

// `QLocale::system()` reflects the KDE/GNOME desktop locale (plan.md: "Qt's
// QLocale::system, which reflects the KDE/GNOME setting"); `bcp47Name()` is
// the exact tag shape `docs/reference/translations.md`'s drop-in contract
// already commits every catalog identifier to ("a BCP 47 language tag in
// the same style ... and the one QLocale::system reports").
inline QString
systemLocaleBcp47Name()
{
  return QLocale::system().bcp47Name();
}

} // namespace pgschema_ui
