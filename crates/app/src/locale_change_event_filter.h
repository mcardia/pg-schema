// Tiny C++ helper the composition root (`main.rs`) needs and neither
// `cxx-qt` nor `cxx-qt-lib` provides out of the box: an event filter that
// forwards `QEvent::LocaleChange` -- Qt's own OS-level signal that the
// KDE/GNOME desktop locale changed while the process is running -- to a
// target QObject's own `refreshSystemLocale` invokable
// (`ui::i18n_bridge::qobject::TranslationBridge::refreshSystemLocale`,
// `crates/ui/src/i18n_bridge.rs`). This closes specs/i18n/spec.md's
// exception-free live-switching FR ("the system-locale change (while in
// system mode)" is one of the two live-switching triggers plan.md names;
// only the settings-driven trigger had a real OS-level wire before this
// task). Mirrors `qobject_variant.h`'s and `crates/ui/src/
// i18n_system_locale.h`'s own "one FFI primitive, `#pragma once` inline
// function/class, own namespace" shape exactly.
//
// Deliberately generic over `QObject`, never over the concrete
// `TranslationBridge` C++ type: dispatching through Qt's own meta-object
// system (`QMetaObject::invokeMethod`, matching `refreshSystemLocale`'s own
// `Q_INVOKABLE` declaration in the generated `ui/src/i18n_bridge.cxxqt.h`)
// means this header never needs to `#include` that generated, cross-crate
// header at all -- there is no `links`-key/`Interface::export` plumbing
// wiring `ui`'s `cxx-qt-build` OUT_DIR into `app`'s own include search path
// (`ui/Cargo.toml` declares no `links` key), so reaching for the concrete
// type here would require adding that plumbing purely for this one call.
// `qobject_variant.h`'s own comment already leans on the identical idea for
// a different call ("the QML engine resolves the actual dynamic type behind
// the pointer... via the object's own meta-object") -- this header applies
// the same idea to a plain method call instead of a `QVariant` conversion.
#pragma once

#include <QtCore/QCoreApplication>
#include <QtCore/QDebug>
#include <QtCore/QEvent>
#include <QtCore/QMetaObject>
#include <QtCore/QObject>
#include <QtCore/QPointer>

namespace pgschema_app {

// Forwards every observed `QEvent::LocaleChange` delivered to the object
// this filter is installed on (via `installLocaleChangeEventFilter` below,
// always the application object itself) to `target`'s own
// "refreshSystemLocale" Q_INVOKABLE, via `Qt::DirectConnection` since the
// filter and the call both run synchronously on the Qt thread that
// delivered the event in the first place (docs/standards/CXX-QT.md: "A
// QObject is touched only from the Qt thread. No exceptions.").
//
// `m_target` is a `QPointer<QObject>`, not a raw `QObject &` (cascade
// finding F2): a raw reference would only stay valid for as long as
// `main.rs`'s `translation_bridge` local outlives `app`/`engine` --  true
// today purely because of Rust's reverse-declaration drop order, an
// invariant nowhere enforced or even documented at the two `let` sites, and
// silently reintroducible as a use-after-free by a future refactor (moving
// the bridge into an `Arc`/`Box`, reordering the `let`s, ...). `QPointer`
// eliminates the invariant outright: it auto-nulls when the referenced
// `QObject` is destroyed, so a `LocaleChange` arriving after the bridge is
// gone (still parented, and therefore still alive, under every startup
// order this codebase actually uses -- this is defense in depth, not a
// signal that the current order is wrong) degrades to the warning below
// instead of dereferencing a dangling pointer.
//
// A dispatch failure -- `m_target` gone, or `invokeMethod` itself returning
// `false` -- is reported via `qWarning()` (cascade finding F4): silently
// discarding `invokeMethod`'s `bool` left no runtime signal at all if the
// hardcoded string `"refreshSystemLocale"` ever drifted from
// `TranslationBridge`'s own `#[cxx_name = "refreshSystemLocale"]`
// (`crates/ui/src/i18n_bridge.rs`) -- a regression that would silently
// break OS-triggered live switching in a release build, caught only by
// this crate's own offscreen unit test. `qWarning()`, not `tracing::warn!`:
// this is C++ code with no Rust `tracing` subscriber in scope; it lands on
// stderr the same way Qt's own internal warnings do, which is the honest
// severity for a defect an operator running from a terminal can see.
class LocaleChangeEventFilter : public QObject
{
public:
  LocaleChangeEventFilter(QObject &target, QObject *parent)
    : QObject(parent)
    , m_target(&target)
  {
  }

protected:
  bool
  eventFilter(QObject *watched, QEvent *event) override
  {
    if (event->type() == QEvent::LocaleChange) {
      if (m_target.isNull()) {
        qWarning() << "LocaleChangeEventFilter: target QObject no longer exists; "
                       "cannot dispatch refreshSystemLocale for this locale change";
      } else if (!QMetaObject::invokeMethod(m_target.data(), "refreshSystemLocale", Qt::DirectConnection)) {
        qWarning() << "LocaleChangeEventFilter: QMetaObject::invokeMethod(\"refreshSystemLocale\") "
                       "found no matching invokable on the target QObject -- OS-triggered live "
                       "language switching is broken until this is fixed";
      }
    }
    return QObject::eventFilter(watched, event);
  }

private:
  QPointer<QObject> m_target;
};

// Installs a `LocaleChangeEventFilter` on `app`, parented to it (Qt's own
// ownership idiom: `QObject::installEventFilter` never transfers ownership
// on its own, so this project gives the filter an explicit `QObject` parent
// instead of leaking it -- the filter is destroyed automatically alongside
// the application object it is installed on and parented to). Takes
// `QCoreApplication&`, not `QObject&`, for `app` specifically: `cxx-qt`
// 0.9.1 only generates one level of `Upcast` (to a type's own immediate
// `#[base = ...]`), and `QGuiApplication`'s (`cxx-qt-lib`) immediate base is
// `QCoreApplication`, not `QObject` -- verified empirically (a first attempt
// at `Pin<&mut QObject>` here failed to compile with "the trait
// `Upcast<cxx_qt::QObject>` is not implemented for `QGuiApplication`").
// `QObject::installEventFilter`/`QCoreApplication::sendEvent` below both
// still resolve on a `QCoreApplication&` through ordinary C++ inheritance
// (`QCoreApplication` publicly inherits `QObject` in real Qt), so no
// explicit C++-side cast is needed either.
inline void
installLocaleChangeEventFilter(QCoreApplication &app, QObject &target)
{
  app.installEventFilter(new LocaleChangeEventFilter(target, &app));
}

// Test-only synthetic trigger (`crates/app/src/locale_change_filter.rs`'s
// own `#[cfg(test)]` module): builds a bare `QEvent(QEvent::LocaleChange)`
// and delivers it to `target` via `QCoreApplication::sendEvent`, exactly
// the mechanism the cascade review at commit fb1915d ruled feasible under
// `QT_QPA_PLATFORM=offscreen` ("the executor's 'unverifiable offscreen'
// justification was corrected on the record (synthetic sendEvent is
// feasible)"). `sendEvent` dispatches synchronously through every filter
// installed on `target` (including a `LocaleChangeEventFilter` installed by
// `installLocaleChangeEventFilter` above) before returning, so a caller
// observes `refreshSystemLocale`'s effect immediately, with no event loop
// to pump.
inline void
sendLocaleChangeEvent(QCoreApplication &target)
{
  QEvent event(QEvent::LocaleChange);
  QCoreApplication::sendEvent(&target, &event);
}

} // namespace pgschema_app
