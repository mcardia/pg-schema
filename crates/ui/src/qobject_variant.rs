//! Wraps an already-constructed, already-`configure`d `#[qml_element]`
//! instance in a `QVariant` so it can be handed to QML as an ordinary
//! runtime property value — the mechanism
//! [`crate::workspace_model::qobject::WorkspaceModel`]'s own
//! `diagramLayoutControllerFor`/`diagramTableModelFor`/`diagramConnectorModelFor`
//! invokables need (`specs/diagram-layout/tasks.md` task 24): a dynamically
//! (per-import) constructed `DiagramLayoutController`/`DiagramTableModel`/
//! `DiagramConnectorModel` triple, handed to QML *after* the engine has
//! already loaded — `QQmlApplicationEngine::set_initial_properties` only
//! ever satisfies a *root* document's own required properties, once, before
//! `load()`; it has no equivalent for a value QML discovers dynamically,
//! later, while already running. `QVariant::fromValue<QObject*>` is standard
//! Qt: the QML engine resolves the *actual* dynamic type behind the pointer
//! (via the object's own meta-object) when the returned `QVariant` is
//! assigned to a `required property` declared as a specific
//! `#[qml_element]` subclass such as `DiagramLayoutController` — this
//! module itself is generic over any `QObject`, never needs to know the
//! concrete subclass, mirroring `crates/app/src/qobject_variant.rs`'s own
//! identical role at that crate's own composition root.
//!
//! Not [`crate::qml_test_qobject_variant`]: that module exists only under
//! this crate's own `test-support` Cargo feature (`crates/ui/build.rs`)
//! and does not exist at all in a normal build — unsuitable for a real,
//! shipped production bridge to depend on. This module is registered
//! unconditionally instead — see `qobject_variant.h`'s own doc for the
//! full duplication rationale.
//!
//! ## [`qobject_to_qvariant_cpp_owned`]: the one every diagram-tab invokable
//! ## actually needs
//!
//! `qobject_variant.h`'s own "`qobjectToQVariantCppOwned`" doc section has
//! the full, live-confirmed rationale (a real double-free, root-caused via
//! `gdb`): a `QObject` with no C++ parent, returned as a `Q_INVOKABLE`
//! method's own return value, defaults to `QQmlEngine::JavaScriptOwnership`
//! — Qt's own documented heuristic for "QML itself should manage this
//! value's lifetime" — even though [`qobject_to_qvariant`] (the plain
//! variant, kept only for parity with `crates/app/src/qobject_variant.rs`'s
//! identical, but differently-used, helper) never sets an ownership either
//! way. [`crate::workspace_model::qobject::WorkspaceModel`]'s own
//! `diagramLayoutControllerFor`/`diagramTableModelFor`/`diagramConnectorModelFor`
//! invokables hand back objects the *Rust* side keeps owning indefinitely
//! (`ui::workspace_model::DiagramTabResources`'s own `cxx::UniquePtr`
//! fields) — exactly the case that default would silently corrupt, so
//! every one of them uses [`qobject_to_qvariant_cpp_owned`] instead.

#[cxx_qt::bridge]
mod ffi {
    unsafe extern "C++" {
        include!(<QtCore/QObject>);
        type QObject = cxx_qt::QObject;

        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
    }

    // A distinct namespace from `qml_test_qobject_variant.rs`'s own
    // identically-shaped, identically-named free function — `qobject_variant.h`'s
    // own doc has the full, live-confirmed "duplicate symbol at link time"
    // rationale for why this cannot reuse `pgschema_ui`.
    #[namespace = "pgschema_ui_variant"]
    unsafe extern "C++" {
        include!("ui/src/qobject_variant.h");

        /// Wraps `obj` in a `QVariant` holding a `QObject*`, with no
        /// ownership change — safe only when `obj` is handed to QML via
        /// `QQmlApplicationEngine::set_initial_properties`/`setContextProperty`
        /// (Qt's own documented `CppOwnership` default for those two paths
        /// specifically), never as a `Q_INVOKABLE` method's own return
        /// value — see the module doc's own
        /// "`qobject_to_qvariant_cpp_owned`" section for why that second
        /// case needs [`qobject_to_qvariant_cpp_owned`] instead.
        #[cxx_name = "qobjectToQVariant"]
        fn qobject_to_qvariant(obj: Pin<&mut QObject>) -> QVariant;

        /// Wraps `obj` in a `QVariant` holding a `QObject*`, first
        /// explicitly forcing `QQmlEngine::CppOwnership` — see the module
        /// doc's own "`qobject_to_qvariant_cpp_owned`" section (and
        /// `qobject_variant.h`'s own fuller rationale) for why this, not
        /// the plain [`qobject_to_qvariant`], is the one every
        /// `Q_INVOKABLE`-return-value use in this crate needs.
        #[cxx_name = "qobjectToQVariantCppOwned"]
        fn qobject_to_qvariant_cpp_owned(obj: Pin<&mut QObject>) -> QVariant;
    }
}

pub use ffi::{qobject_to_qvariant, qobject_to_qvariant_cpp_owned};
