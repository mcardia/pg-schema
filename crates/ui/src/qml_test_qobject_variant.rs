//! Test-only FFI helper (`crates/ui/tests/i18n_qml_smoke.rs`, task 11 of
//! `specs/i18n/tasks.md`): wraps an already-constructed, already-`configure`d
//! `#[qml_element]` instance in a `QVariant` so it can be handed to
//! `QQmlApplicationEngine::set_initial_properties` before `load_data`
//! runs — the exact same need `crates/app/src/qobject_variant.rs` fills for
//! the real composition root, duplicated here (see `qml_test_qobject_variant.h`'s
//! own doc for why) rather than shared across the crate boundary.
//!
//! Kept in its own bridge file, separate from [`crate::qml_smoke_probe`]'s
//! own `#[qobject] type QmlSmokeProbe`: `cxx-qt` generates its own internal
//! `QObject` binding for a `#[qobject]` type declared with no explicit
//! `#[base = ...]`, which collides with a manual `type QObject = cxx_qt::QObject;`
//! declared in that same bridge module — verified empirically ("the type
//! `QObject` is defined multiple times").
//!
//! Always compiled like every other file `build.rs` registers
//! (`cxx-qt-build` has no `cfg(test)` awareness); `pub` on this library
//! crate exempts it from `dead_code` even though nothing inside this crate
//! itself calls it (mirrors [`crate::qml_smoke_probe`]'s own identical
//! note).

#[cxx_qt::bridge]
mod ffi {
    unsafe extern "C++" {
        include!(<QtCore/QObject>);
        type QObject = cxx_qt::QObject;

        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[namespace = "pgschema_ui"]
    unsafe extern "C++" {
        include!("ui/src/qml_test_qobject_variant.h");

        /// Wraps `obj` in a `QVariant` holding a `QObject*` — see the
        /// module doc for the full rationale.
        #[cxx_name = "qobjectToQVariant"]
        fn qobject_to_qvariant(obj: Pin<&mut QObject>) -> QVariant;
    }
}

pub use ffi::qobject_to_qvariant;
