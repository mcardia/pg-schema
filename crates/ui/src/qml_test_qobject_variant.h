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
#include <QtGui/QWindow>
// `<QtTest/QTest>` alone does not pull in `QTest::keyClick` — that lives in
// `qtestkeyboard.h`, only included transitively via the GUI-flavored
// `qtest_gui.h` umbrella (verified against this system's installed Qt
// 6.11.1 headers: `<QtTest/qtest.h>` includes `qtestcase.h`/`qtestdata.h`/…
// but not `qtestkeyboard.h`; `qtest_gui.h` is the one that does, alongside
// `qtestmouse.h`/`qtesttouch.h`/`qtestwheel.h`).
#include <QtTest/qtest_gui.h>

namespace pgschema_ui {

inline QVariant
qobjectToQVariant(QObject &obj)
{
  return QVariant::fromValue(&obj);
}

// Real key injection for the undo/redo shortcut-routing test
// (`crates/ui/tests/undo_redo_shortcuts_qml.rs`, task 6 of
// `specs/undo-history/tasks.md`): three tiny helpers built on the public,
// documented `QTest` API (`Qt6Test`, linked only for the `test-support`
// build — see `crates/ui/build.rs`'s own `qt_module("Test")` call) rather
// than a hand-rolled approximation of native key delivery.
//
// `QQmlApplicationEngine::objectCreated`'s `qobject` parameter
// (`cxx-qt-lib`'s `qqmlapplicationengine.rs`) is a raw `*mut QObject`, not a
// typed handle to the loaded document's root `Window` -- these three
// functions all take a raw `QObject *` for exactly that reason (mirroring
// that same signal's own raw-pointer shape) and `qobject_cast` it to
// `QWindow *` internally, rather than asking the Rust test to construct a
// `Pin<&mut QObject>` from a bare pointer it was only ever handed as one.
// `nullptr` in or a failed cast out is treated as "not actually a QWindow"
// and reported to the caller (or silently no-oped for the two `send*`
// functions below) rather than dereferenced -- never expected in practice,
// since this test's own documents always root at a `Window`, but a
// deliberate defensive check rather than an assumed invariant.

// Shows `maybeWindow` (a `QWindow`) so a subsequent `sendUndoShortcut`/
// `sendRedoShortcut` call delivers through a properly initialized window.
// Returns `false` without doing anything if `maybeWindow` is not actually a
// `QWindow`.
inline bool
showWindowForKeyInjection(QObject *maybeWindow)
{
  QWindow *window =
    maybeWindow != nullptr ? qobject_cast<QWindow *>(maybeWindow) : nullptr;
  if (window == nullptr) {
    return false;
  }
  window->show();
  return true;
}

// Synthesizes a real Ctrl+Z press-then-release on `maybeWindow` via
// `QTest::keyClick` -- delivered to whichever item currently holds active
// focus in that window, exactly like a physical keypress would (Qt's full
// `ShortcutOverride`-then-shortcut-map-then-plain-key-event dispatch, not
// merely a `QAction`-style `trigger()` call that would bypass the very
// routing this test exists to prove). A no-op if `maybeWindow` is not
// actually a `QWindow`.
inline void
sendUndoShortcut(QObject *maybeWindow)
{
  QWindow *window =
    maybeWindow != nullptr ? qobject_cast<QWindow *>(maybeWindow) : nullptr;
  if (window == nullptr) {
    return;
  }
  QTest::keyClick(window, Qt::Key_Z, Qt::ControlModifier);
}

// The Ctrl+Shift+Z sibling of `sendUndoShortcut` above.
inline void
sendRedoShortcut(QObject *maybeWindow)
{
  QWindow *window =
    maybeWindow != nullptr ? qobject_cast<QWindow *>(maybeWindow) : nullptr;
  if (window == nullptr) {
    return;
  }
  QTest::keyClick(window, Qt::Key_Z, Qt::ControlModifier | Qt::ShiftModifier);
}

} // namespace pgschema_ui
