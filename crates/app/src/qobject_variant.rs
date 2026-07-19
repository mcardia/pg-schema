//! The one FFI primitive `main.rs`'s composition root needs beyond what
//! `cxx-qt`/`cxx-qt-lib` already provides: wrapping an already-constructed,
//! already-`configure`d `#[qml_element]` instance (`ui`'s `DefinitionsModel`/
//! `ConnectionManagerBridge`) in a `QVariant` so it can be handed to
//! `QQmlApplicationEngine::set_initial_properties` before `load()` runs —
//! the mechanism `main.qml`'s `required property` declarations expect
//! (docs/standards/CXX-QT.md's "Application entry" recipe; `main.rs`'s own
//! module doc has the full startup-sequence rationale).
//!
//! `cxx_qt::QObject` is the same opaque type every `#[qobject]` type's
//! `cxx_qt::casting::Upcast<QObject>` impl (generated automatically for
//! every `#[qobject]`, regardless of its declared `#[base = ...]`) upcasts
//! to — referencing it here by path, rather than redeclaring it, is cxx's
//! ordinary "shared opaque type across bridges" mechanism (the same
//! pattern `cxx-qt-lib`'s own bridge modules use for `QCoreApplication`,
//! `QObject`, and friends).

#[cxx_qt::bridge]
mod ffi {
    unsafe extern "C++" {
        include!(<QtCore/QObject>);
        type QObject = cxx_qt::QObject;

        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[namespace = "pgschema_app"]
    unsafe extern "C++" {
        include!("app/src/qobject_variant.h");

        /// Wraps `obj` in a `QVariant` holding a `QObject*` — see the
        /// module doc for why this is safe and sufficient for
        /// `set_initial_properties` even though the static type here is
        /// merely the base `QObject`.
        #[cxx_name = "qobjectToQVariant"]
        fn qobject_to_qvariant(obj: Pin<&mut QObject>) -> QVariant;
    }
}

pub use ffi::qobject_to_qvariant;
