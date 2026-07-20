//! The QML smoke tests (task 11 of `specs/i18n/tasks.md`, plan.md's "QML
//! smoke" test-strategy row): "Language picker lists system + catalogs;
//! live switch re-renders visible text; no literal user-facing strings
//! (lint per QT-QML.md)." This file owns the first two — a real
//! `QQmlApplicationEngine` run under the offscreen platform, not a
//! Rust-level proxy for one — proving `crates/ui/qml/SettingsDialog.qml`'s
//! own binding idiom (`{ translationBridge.revision; return
//! translationBridge.tr(key); }`) genuinely re-evaluates inside a real Qt
//! Quick engine. The third (the no-literal-strings lint) is a separate,
//! static test: `crates/ui/tests/i18n_no_literal_strings_lint.rs`.
//!
//! Both proofs live in **one** `#[test]` function, deliberately: Qt allows
//! only one `QGuiApplication` per process, and a plain `cargo test` run
//! (still valid locally per `docs/standards/TESTING.md`) executes every
//! `#[test]` in one integration-test file inside the same process by
//! default — two separate tests each constructing their own
//! `QGuiApplication` was verified, empirically, to abort that process
//! (`SIGABRT`) under that runner. `cargo-nextest` (this project's primary
//! runner) would have isolated them into separate processes and hidden the
//! problem; merging into one test avoids relying on that isolation at all.
//!
//! ## Harness design
//!
//! `docs/standards/TESTING.md` names "Qt Quick Test" as this project's QML
//! smoke-test tool, with the explicit fallback this task's own brief also
//! grants ("Qt Quick Test or an equivalent offscreen QML-engine harness").
//! This file takes that fallback, deliberately: `qmltestrunner` (Qt Quick
//! Test's own CLI runner) loads a *directory* of `.qml` `TestCase` files and
//! resolves `import` statements against `QML_IMPORT_PATH`/plugin
//! directories on disk — this project's QML is never such a directory. It
//! is compiled into the `PgSchema.ConnectionManagement` `QmlModule`
//! (`crates/ui/build.rs`) as a Qt Resource statically linked into whichever
//! binary links this crate, exactly the "compiled into resources, never
//! loaded loose from disk" rule `docs/standards/QT-QML.md` requires. Wiring
//! `qmltestrunner` to that would mean teaching `cxx-qt-build` to also
//! produce a standalone, dynamically loadable module directory — real,
//! separate build-graph work this task's own scope line ("if you must
//! introduce test infrastructure... record the design") does not ask for.
//!
//! The equivalent this file builds instead: a real, offscreen
//! `QGuiApplication` + `QQmlApplicationEngine` — the exact application
//! object types `crates/app/src/main.rs`'s own composition root
//! constructs — loading a small ad hoc QML test document via
//! `QQmlApplicationEngine::load_data` (no file on disk needed) that
//! `import`s `PgSchema.ConnectionManagement 1.0`. Because this test binary
//! links `ui` directly, that module's static registration (the same
//! mechanism the real `app` binary relies on for `qrc:/qt/qml/PgSchema/
//! ConnectionManagement/qml/main.qml`) is already active — no import path
//! wiring needed. The test document is bound to a real, `configure`d
//! `TranslationBridge` (this crate's real production bridge, not a test
//! double) and reports every value under test back to a
//! [`ui::qml_smoke_probe`] instance (see that module's own doc for why a
//! `#[qml_element]` probe replaces a generic `QObject::property()`-reading
//! C++ helper this crate would otherwise need to hand-write).
//!
//! ## What each assertion proves
//!
//! - **Picker** (criterion (a), spec.md: "Settings offer 'system' plus
//!   every registered catalog"): the test document evaluates the exact same
//!   `[systemOption].concat(availableLanguages())` shape
//!   `SettingsDialog.qml`'s own `languageOptions()` builds, through a real
//!   `TranslationBridge.availableLanguages()` invokable call inside a real
//!   QML engine, and reports the resulting count plus each entry's
//!   `identifier`/`displayName`. With the real `shipped_catalogs()` (en +
//!   pt-BR after this task's own deliverable 1), this proves the picker's
//!   data source lists exactly the two shipped catalogs by their own
//!   self-declared names, in the registry's stable sorted order.
//! - **Live switch** (criterion (b), spec.md: "the UI switches live (no
//!   restart)"): a real `Text.text` property — the literal QML property
//!   production `Label`/`Text` items bind for visible text — is captured
//!   before and after a live `setLanguageOverrideSpecific("pt-BR")` call on
//!   the *same* bridge instance the QML document is bound to. The two
//!   captured values are cross-checked against `TranslationBridge.tr(...)`
//!   called directly from Rust at the same two moments (never a hardcoded
//!   translated string in this test — DRY, and immune to future prose
//!   edits), and asserted to differ.
//!
//! Both assertions exercise the same production code paths
//! `SettingsDialog.qml` uses (`tr`, `availableLanguages`, `revision`), just
//! through a minimal, purpose-built document rather than the real dialog —
//! loading `SettingsDialog.qml` itself was considered and rejected: it is a
//! `Dialog` (`QtQuick.Controls`), and while a `Dialog` *can* be instantiated
//! headlessly without ever being shown, reaching its `contentItem`'s nested
//! `ComboBox` (`languageCombo`) to read its `count`/`model` back would need
//! `objectName`-based `QObject::findChild` lookups this project's QML never
//! sets (`id:` is a compile-time handle, not a runtime `objectName`) — the
//! probe-based design below reaches the same underlying data with no new
//! QML-side instrumentation needed in the shipped files themselves.
//!
//! - **ComboBox resync across a live switch** (cascade finding F3): a third
//!   proof, added after the first cascade round on this task. Both
//!   `ConnectionEditorForm.qml`'s `tlsCombo` and `SettingsDialog.qml`'s
//!   `languageCombo` share one non-trivial idiom this file did not
//!   originally exercise — a `ComboBox` whose `model` rebinds on
//!   `revision` (so its own item text retranslates) paired with an
//!   independent property that survives the rebind and resyncs
//!   `currentIndex` via `onModelChanged` (because reassigning `model`
//!   resets a `ComboBox`'s `currentIndex` to `-1` otherwise — Qt Quick
//!   Controls' own documented behavior). `TEST_DOCUMENT_QML`'s own
//!   `comboUnderTest` mirrors that idiom exactly, reusing the real
//!   `connection-editor-tls-option-*` catalog keys `tlsCombo` itself
//!   renders, and the test below asserts the *selected item* (not just a
//!   numeric index in isolation) survives a live `pt-BR` switch: the index
//!   stays `1` and the rendered text moves from `tlsCombo`'s own English
//!   "Require" to its own Portuguese "Exigir", cross-checked against
//!   `tr()` called directly — never a hardcoded translated string in this
//!   test.

use std::sync::Arc;

use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString,
    QUrl,
};

use ui::i18n::bridge_state::LanguageOverridePersister;
use ui::i18n::catalog::{CatalogRegistry, shipped_catalogs};
use ui::i18n::resolver::Resolver;
use ui::i18n::selector::LanguageOverride;
use ui::i18n_bridge::qobject::TranslationBridge;
use ui::qml_smoke_probe::qobject::QmlSmokeProbe;
use ui::qml_test_qobject_variant::qobject_to_qvariant;

/// A no-op sink: this test never triggers a settings-driven override change
/// through the bridge's own `set_language_override_specific` invokable in a
/// way that needs persistence observed — it only needs the resolved active
/// language to move, which `TranslationBridgeState::set_override` does
/// regardless of whether a persister is attached (mirrors
/// `ui::i18n::bridge_state`'s own `no_persister_injected_is_a_silent_no_op`
/// test, applied here through the real `#[qobject]` instead of the bare
/// state).
struct NoopPersister;

impl LanguageOverridePersister for NoopPersister {
    fn persist(&self, _override_: &LanguageOverride) {}
}

/// The ad hoc QML test document: a real, visible-text-bearing `Text` item
/// plus three plain properties, all reporting through `probe.record(...)`,
/// and a `ComboBox` (`comboUnderTest`) mirroring `tlsCombo`'s/
/// `languageCombo`'s own model-rebind-plus-resync idiom (cascade finding
/// F3 — see this file's own module doc). Mirrors `crates/ui/qml/
/// SettingsDialog.qml`'s own binding idiom exactly (`{
/// translationBridge.revision; return translationBridge.tr(key); }`) — see
/// this file's own module doc for why a minimal document, not the real
/// dialog, is loaded.
const TEST_DOCUMENT_QML: &str = r#"
import QtQuick
import QtQuick.Controls
import PgSchema.ConnectionManagement 1.0

Text {
    id: root

    required property TranslationBridge translationBridge
    required property QmlSmokeProbe probe

    // The independent value `comboUnderTest`'s own model-rebind resync
    // reads from — exactly `ConnectionEditorForm.qml`'s `tlsSelectedIndex`
    // property, one level up from this ad hoc document. Deliberately not
    // index 0: a resync bug that silently resets selection to 0 on every
    // rebind would otherwise go unnoticed.
    property int comboSelectedIndex: 1

    text: {
        root.translationBridge.revision;
        return root.translationBridge.tr("settings-dialog-title");
    }
    onTextChanged: root.probe.record("greeting", root.text)

    property string systemOptionLabel: {
        root.translationBridge.revision;
        return root.translationBridge.tr("settings-language-system-option");
    }
    onSystemOptionLabelChanged: root.probe.record("system-option-label", root.systemOptionLabel)

    property var catalogEntries: {
        root.translationBridge.revision;
        return root.translationBridge.availableLanguages();
    }
    onCatalogEntriesChanged: {
        root.probe.record("catalog-count", root.catalogEntries.length.toString());
        for (let i = 0; i < root.catalogEntries.length; i++) {
            root.probe.record("catalog-" + i + "-identifier", root.catalogEntries[i].identifier);
            root.probe.record("catalog-" + i + "-display-name", root.catalogEntries[i].displayName);
        }
    }

    Component.onCompleted: {
        root.probe.record("greeting", root.text);
        root.probe.record("system-option-label", root.systemOptionLabel);
        root.probe.record("catalog-count", root.catalogEntries.length.toString());
        for (let i = 0; i < root.catalogEntries.length; i++) {
            root.probe.record("catalog-" + i + "-identifier", root.catalogEntries[i].identifier);
            root.probe.record("catalog-" + i + "-display-name", root.catalogEntries[i].displayName);
        }
    }

    ComboBox {
        id: comboUnderTest

        // Mirrors `ConnectionEditorForm.qml`'s `tlsCombo` exactly: reuses
        // its own real catalog keys, rebinds on `revision`, and resyncs
        // `currentIndex` from the independent `comboSelectedIndex` property
        // on every rebind (`onModelChanged` fires on the initial binding
        // evaluation too, not only a later live switch — the same
        // documented behavior `languageCombo`/`tlsCombo` already rely on).
        model: {
            root.translationBridge.revision;
            return [root.translationBridge.tr("connection-editor-tls-option-disable"), root.translationBridge.tr("connection-editor-tls-option-require"), root.translationBridge.tr("connection-editor-tls-option-verify-full")];
        }
        onModelChanged: comboUnderTest.currentIndex = root.comboSelectedIndex
        onCurrentIndexChanged: root.probe.record("combo-current-index", comboUnderTest.currentIndex.toString())
        onCurrentTextChanged: root.probe.record("combo-current-text", comboUnderTest.currentText)
    }
}
"#;

/// Builds a real, `configure`d `TranslationBridge` over the real shipped
/// catalogs (en + pt-BR) — the same `shipped_catalogs()` the composition
/// root embeds, so this test proves the real, shipped translation content,
/// not a fixture catalog.
fn configured_bridge() -> cxx::UniquePtr<TranslationBridge> {
    let registry = Arc::new(CatalogRegistry::discover(&shipped_catalogs(), None));
    let resolver = Arc::new(Resolver::new());
    let persister: Arc<dyn LanguageOverridePersister> = Arc::new(NoopPersister);

    let mut bridge = TranslationBridge::new();
    bridge.pin_mut().configure(
        registry,
        resolver,
        // A live catalog identifier, not "system": this test drives the
        // language switch itself (`set_language_override_specific`), and
        // pinning to a known-good starting catalog keeps the initial
        // rendered text independent of this sandbox's own system locale
        // (mirrors `crates/app/src/locale_change_filter.rs`'s own
        // determinism rationale for its synthetic-event test).
        LanguageOverride::Specific("en".to_string()),
        None,
        persister,
    );
    bridge
}

#[test]
fn the_picker_and_a_live_language_switch_both_work_through_a_real_qml_engine() {
    // SAFETY: mutating the process environment races with reads from other
    // threads. `cargo-nextest` (TESTING.md's primary runner) isolates each
    // `#[test]` into its own process regardless, and Qt allows only one
    // `QGuiApplication` per process -- this file deliberately has exactly
    // one `#[test]` function for that reason (a second one constructing its
    // own `QGuiApplication` would abort the process under the plain `cargo
    // test` fallback, which runs every test in one integration-test binary
    // in the same process by default -- verified empirically before this
    // file settled on one merged test; see
    // `crates/app/src/locale_change_filter.rs`'s own doc for the identical
    // "only test... construct a real QGuiApplication" precedent, there
    // enforced by convention across sibling tests in the same file rather
    // than by construction).
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut bridge = configured_bridge();
    let mut probe = QmlSmokeProbe::new();

    let mut app = QGuiApplication::new();
    let Some(app) = app.as_mut() else {
        panic!("QGuiApplication::new() returned a null pointer under the offscreen platform");
    };
    let _app = app; // keep the application object alive for the engine below

    let mut engine = QQmlApplicationEngine::new();
    let Some(mut engine) = engine.as_mut() else {
        panic!("QQmlApplicationEngine::new() returned a null pointer");
    };

    let mut initial_properties = QMap::<QMapPair_QString_QVariant>::default();
    initial_properties.insert(
        QString::from("translationBridge"),
        qobject_to_qvariant(bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("probe"),
        qobject_to_qvariant(probe.pin_mut().upcast_pin()),
    );
    engine.as_mut().set_initial_properties(&initial_properties);

    let loaded = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let loaded_flag = std::sync::Arc::clone(&loaded);
    let _guard = engine
        .as_mut()
        .on_object_created(move |_engine, qobject, _url| {
            loaded_flag.store(!qobject.is_null(), std::sync::atomic::Ordering::SeqCst);
        });
    engine.as_mut().load_data(
        &QByteArray::from(TEST_DOCUMENT_QML.as_bytes()),
        &QUrl::from("file:///i18n_qml_smoke_test.qml"),
    );
    assert!(
        loaded.load(std::sync::atomic::Ordering::SeqCst),
        "the ad hoc QML test document failed to load — see stderr above for the QML engine's \
         own diagnostic"
    );

    // --- (a) the picker lists "system" + every shipped catalog's own
    // self-declared display name ------------------------------------------
    assert_eq!(
        probe.pin_mut().recorded("catalog-count"),
        Some("2".to_string()),
        "the picker's data source (availableLanguages()) must list exactly the two shipped \
         catalogs (en, pt-BR)"
    );
    assert_eq!(
        probe.pin_mut().recorded("catalog-0-identifier"),
        Some("en".to_string())
    );
    assert_eq!(
        probe.pin_mut().recorded("catalog-0-display-name"),
        Some("English".to_string())
    );
    assert_eq!(
        probe.pin_mut().recorded("catalog-1-identifier"),
        Some("pt-BR".to_string())
    );
    assert_eq!(
        probe.pin_mut().recorded("catalog-1-display-name"),
        Some("Português (Brasil)".to_string())
    );
    assert_eq!(
        probe.pin_mut().recorded("system-option-label"),
        Some(
            bridge
                .pin_mut()
                .tr(&QString::from("settings-language-system-option"))
                .to_string()
        ),
        "the picker's own \"system\" label, resolved through the same tr() call \
         SettingsDialog.qml makes"
    );

    // --- (b) a live language switch re-renders the QML-bound visible text -
    let key = QString::from("settings-dialog-title");
    let before_from_bridge = bridge.pin_mut().tr(&key).to_string();
    let before_from_qml = probe
        .pin_mut()
        .recorded("greeting")
        .expect("the QML text binding must have reported an initial value");
    assert_eq!(
        before_from_qml, before_from_bridge,
        "the real QML Text.text binding must render exactly what tr() resolves at load time"
    );

    // --- (c) the ComboBox resync survives a live switch (cascade F3) ------
    let tls_require_key = QString::from("connection-editor-tls-option-require");
    let before_combo_index = probe
        .pin_mut()
        .recorded("combo-current-index")
        .expect("the ComboBox must have reported an initial currentIndex");
    let before_combo_text = probe
        .pin_mut()
        .recorded("combo-current-text")
        .expect("the ComboBox must have reported an initial currentText");
    assert_eq!(
        before_combo_index, "1",
        "the independent comboSelectedIndex property must have resynced currentIndex on the \
         model's initial binding evaluation, exactly like tlsCombo/languageCombo already do"
    );
    assert_eq!(
        before_combo_text,
        bridge.pin_mut().tr(&tls_require_key).to_string(),
        "the selected item's own rendered text must match tr() for the same key at load time"
    );

    let changed = bridge
        .pin_mut()
        .set_language_override_specific(&QString::from("pt-BR"));
    assert!(
        changed,
        "sanity check: switching from en to pt-BR must resolve to a different active catalog"
    );

    let after_from_bridge = bridge.pin_mut().tr(&key).to_string();
    let after_from_qml = probe
        .pin_mut()
        .recorded("greeting")
        .expect("the QML text binding must have re-reported after the live switch");

    assert_eq!(
        after_from_qml, after_from_bridge,
        "the real QML Text.text binding must re-render exactly what tr() now resolves, with no \
         restart and no QML reload"
    );
    assert_ne!(
        before_from_qml, after_from_qml,
        "the visible text must actually have changed — a live switch that leaves the rendered \
         text untouched would be a false pass"
    );

    // The model rebuild (triggered by the same `revision` bump) resets
    // ComboBox's own `currentIndex` to -1 unless something resyncs it —
    // this is exactly the fix under test (`onModelChanged: currentIndex =
    // comboSelectedIndex`, mirroring tlsCombo/languageCombo). Asserting the
    // *selected item*, not just a raw index, is deliberate: an index alone
    // surviving would not prove the fix actually re-selected the right
    // logical item rather than, say, coincidentally landing on the same
    // number after a reset-to-0-then-something-else sequence.
    let after_combo_index = probe
        .pin_mut()
        .recorded("combo-current-index")
        .expect("the ComboBox must have re-reported currentIndex after the model rebuild");
    let after_combo_text = probe
        .pin_mut()
        .recorded("combo-current-text")
        .expect("the ComboBox must have re-reported currentText after the model rebuild");
    assert_eq!(
        after_combo_index, "1",
        "the selected TLS mode (index 1, \"Require\") must survive the live language switch — \
         a missing or broken resync would leave this at -1 or reset it to 0"
    );
    assert_eq!(
        after_combo_text,
        bridge.pin_mut().tr(&tls_require_key).to_string(),
        "the selected item's rendered text must now be the pt-BR translation of the same key"
    );
    assert_ne!(
        before_combo_text, after_combo_text,
        "the selected item's own text must actually have retranslated, not merely kept the \
         same index while showing stale English text"
    );
}
