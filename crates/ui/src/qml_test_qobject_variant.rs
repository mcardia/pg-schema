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
//!
//! ## Task 6: real key injection for the undo/redo shortcut-routing test
//!
//! [`show_window_for_key_injection`]/[`send_undo_shortcut`]/
//! [`send_redo_shortcut`] (`specs/undo-history/tasks.md` task 6) back
//! `crates/ui/tests/undo_redo_shortcuts_qml.rs` — see
//! `qml_test_qobject_variant.h`'s own doc for the full rationale (built on
//! the public `QTest::keyClick`, linked only for the `test-support` build
//! via `crates/ui/build.rs`'s conditional `qt_module("Test")`). All three
//! take a raw `*mut QObject`, matching
//! `cxx_qt_lib::QQmlApplicationEngine::object_created`'s own signal
//! parameter shape exactly — the test hands these functions the same raw
//! pointer that signal already gave it, with no `Pin<&mut QObject>`
//! reconstruction step in between; the `unsafe fn` marker below mirrors
//! `object_created`'s own (`qqmlapplicationengine.rs`'s `unsafe fn
//! objectCreated(..., qobject: *mut QObject, ...)`).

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

        /// See the module doc's "Task 6" section and
        /// `qml_test_qobject_variant.h`'s own doc.
        ///
        /// # Safety
        ///
        /// `maybe_window` must be either null or a currently-valid `QObject*`
        /// — exactly what `QQmlApplicationEngine::object_created` hands its
        /// caller. The C++ side never dereferences it without a null check
        /// first (`qml_test_qobject_variant.h`'s own `showWindowForKeyInjection`).
        //
        // `#[allow]`: the `# Safety` section above is real and present in
        // this source, but `cxx`'s bridge macro does not forward this outer
        // doc comment to the raw `extern "C"` FFI item it synthesizes for a
        // free function taking a bare `*mut QObject` (unlike `cxx-qt`'s own
        // `extern "RustQt"` handling for `#[inherit]` methods, e.g.
        // `crate::definitions_model`'s `begin_insert_rows`, which does) —
        // verified empirically: `clippy::missing_safety_doc` still fires
        // here with an identically-shaped `# Safety` section present.
        #[allow(clippy::missing_safety_doc)]
        #[cxx_name = "showWindowForKeyInjection"]
        unsafe fn show_window_for_key_injection(maybe_window: *mut QObject) -> bool;

        /// See [`show_window_for_key_injection`]'s doc.
        ///
        /// # Safety
        ///
        /// Same precondition as [`show_window_for_key_injection`].
        #[allow(clippy::missing_safety_doc)] // see show_window_for_key_injection's own note
        #[cxx_name = "sendUndoShortcut"]
        unsafe fn send_undo_shortcut(maybe_window: *mut QObject);

        /// See [`show_window_for_key_injection`]'s doc.
        ///
        /// # Safety
        ///
        /// Same precondition as [`show_window_for_key_injection`].
        #[allow(clippy::missing_safety_doc)] // see show_window_for_key_injection's own note
        #[cxx_name = "sendRedoShortcut"]
        unsafe fn send_redo_shortcut(maybe_window: *mut QObject);
    }
}

pub use ffi::{
    qobject_to_qvariant, send_redo_shortcut, send_undo_shortcut, show_window_for_key_injection,
};
