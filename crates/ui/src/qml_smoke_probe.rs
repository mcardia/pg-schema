//! A test-only `#[qml_element]` probe QObject
//! (`crates/ui/tests/i18n_qml_smoke.rs`, task 11 of `specs/i18n/tasks.md`'s
//! QML smoke-test harness): every value a loaded QML test document reports
//! back via [`qobject::QmlSmokeProbe::record`] is captured here, in plain
//! Rust, so the smoke test can assert against a real `QQmlApplicationEngine`
//! run without needing a generic `QObject::property()`-reading C++ helper
//! (neither `cxx-qt` nor `cxx-qt-lib` 0.9.1 exposes Qt's dynamic property
//! system). This follows exactly this crate's own established
//! `#[qobject]`/`#[qml_element]`/`#[qinvokable]` shape
//! ([`crate::i18n_bridge`], [`crate::definitions_model`],
//! [`crate::connection_manager`]) rather than a new mechanism: the test QML
//! document calls `probe.record(key, value)` the same way it calls
//! `translationBridge.tr(key)`.
//!
//! Registered in the same `PgSchema.ConnectionManagement` `QmlModule` every
//! other `#[qml_element]` type in this crate belongs to
//! (`crates/ui/build.rs`), so `import PgSchema.ConnectionManagement 1.0`
//! makes `QmlSmokeProbe` available to the test document exactly like
//! `TranslationBridge`.
//!
//! Always compiled (`cxx-qt-build` processes every file `build.rs`
//! registers regardless of `cfg(test)` — the same constraint
//! `crates/app/src/locale_change_filter.rs`'s own module doc records for its
//! own test-only surface), but constructed only by
//! `crates/ui/tests/i18n_qml_smoke.rs`. Unlike that binary-crate file,
//! nothing here needs `#[allow(dead_code)]`: `crates/ui` is a *library*
//! crate, so an unused-in-crate `pub` item is exempt from `dead_code`
//! (rustc's dead-code analysis assumes a downstream crate — here, the
//! integration test — might call it).

use std::collections::HashMap;
use std::sync::Mutex;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        /// The smoke-test probe singleton — see the module doc above.
        #[qobject]
        #[qml_element]
        type QmlSmokeProbe = super::QmlSmokeProbeRust;

        /// Records `value` under `key`, overwriting whatever was previously
        /// recorded for the same `key` — the smoke test reads the latest
        /// value back via [`super::QmlSmokeProbeRust::recorded`] after
        /// triggering a live language switch, so only the most recent
        /// report per key matters.
        #[cxx_name = "record"]
        #[qinvokable]
        fn record(self: &QmlSmokeProbe, key: &QString, value: &QString);
    }

    #[namespace = "rust::cxxqtlib1"]
    unsafe extern "C++" {
        include!("cxx-qt-lib/common.h");

        /// Constructs a new probe on the heap — mirrors
        /// `crate::i18n_bridge::qobject::TranslationBridge::new`'s identical
        /// rationale (the test harness is the one caller outside QML that
        /// needs an instance to hand to `set_initial_properties`).
        #[cxx_name = "make_unique"]
        fn qml_smoke_probe_new() -> UniquePtr<QmlSmokeProbe>;
    }
}

/// The backing Rust struct for [`qobject::QmlSmokeProbe`]. A plain
/// `Mutex<HashMap<..>>`, not `Arc`-shared: nothing outside the QObject
/// itself ever needs to read it — the test reads back through the same
/// `cxx::UniquePtr<QmlSmokeProbe>` handle it constructed and handed to the
/// engine, exactly like it reads `TranslationBridge::revision()` back
/// through its own handle.
#[derive(Default)]
pub struct QmlSmokeProbeRust {
    values: Mutex<HashMap<String, String>>,
}

impl qobject::QmlSmokeProbe {
    /// Constructs a new, empty probe.
    pub fn new() -> cxx::UniquePtr<Self> {
        qobject::qml_smoke_probe_new()
    }

    pub fn record(&self, key: &cxx_qt_lib::QString, value: &cxx_qt_lib::QString) {
        self.values
            .lock()
            .unwrap()
            .insert(key.to_string(), value.to_string());
    }

    /// The most recently recorded value for `key`, if any.
    pub fn recorded(&self, key: &str) -> Option<String> {
        self.values.lock().unwrap().get(key).cloned()
    }
}
