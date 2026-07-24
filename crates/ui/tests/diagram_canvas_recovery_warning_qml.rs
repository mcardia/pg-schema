//! `DiagramCanvas.qml`'s own corrupt-layout-data recovery-warning wiring —
//! the missing QML-level leg `specs/diagram-layout/tasks.md` task 22 (Fix 5)
//! closes: plan.md's own test-strategy row names "corrupt-layout warning" as
//! one of three view-model/QML test legs for this task, but until this file,
//! only `crates/ui/src/diagram_layout_controller.rs`'s own `#[cfg(test)]
//! mod tests` covered `take_recovery_warning`/`has_recovery_warning` — at
//! the Rust-only, no-QML-engine level. No test exercised the actual new QML
//! logic (`Component.onCompleted` → `takeRecoveryWarning()` →
//! `recoveryWarningLabel`) through a real `QQmlApplicationEngine`, the same
//! gap `crates/ui/tests/workspace_recovery_warning_qml.rs` already closed
//! once for `ConnectionManager.qml`'s identical corrupt-file-recovery-notice
//! pattern — this file mirrors that one's own structure directly, applied to
//! `DiagramCanvas.qml`/`DiagramLayoutController::configure_layout_store`
//! instead of `ConnectionManager.qml`/`DefinitionsModel::configure`+`load`.
//!
//! ## Why a `Timer` + `app.exec()`, unlike `workspace_recovery_warning_qml.rs`
//!
//! `workspace_recovery_warning_qml.rs`'s own no-`app.exec()` technique
//! relies on `main.qml`'s own root-level auto-open logic running as a
//! *direct* consequence of `Loader.setSource(...)` synchronously
//! instantiating `ConnectionManager.qml` — a `Loader`-specific completion
//! guarantee that file's own module doc documents precisely. This file
//! mounts `DiagramCanvas.qml` directly, with no `Loader` in between, and
//! Qt/QML's own documented `Component.completed()` ordering across sibling
//! and parent/child objects *within the same document* is unspecified in
//! general — empirically, this wrapper's own root `Item` was observed
//! completing *before* the nested `DiagramCanvas` finished draining
//! `takeRecoveryWarning()`, the reverse of what a bottom-up assumption would
//! predict. Rather than lean on an unspecified ordering, this file uses the
//! same `Timer` + `app.exec()` + `Qt.quit()` pattern
//! `crates/ui/tests/diagram_canvas_layout_mode_qml.rs`'s own module doc
//! already establishes and justifies for this exact feature's other task-22
//! QML tests — a real event-loop turn between mounting and reading is
//! sufficient regardless of completion order, since `configure_layout_store`
//! and `DiagramCanvas.qml`'s own `Component.onCompleted` are both already
//! synchronous by the time any timer fires.
//!
//! `configure_layout_store` is `pub fn`, not `#[qinvokable]` — called
//! directly from Rust, before the engine mounts, exactly like `load_graph`
//! already is in `crates/ui/tests/diagram_canvas_layout_mode_qml.rs`'s own
//! established task-22 QML tests; nothing structurally prevents this test.
//!
//! ## `FakeLayoutStore` is local, not reused
//!
//! `crate::diagram_layout_controller`'s own `#[cfg(test)] mod tests` module
//! defines an identically-shaped `FakeLayoutStore` fixture, but it is
//! `cfg(test)`-private to that crate's own unit-test binary and unreachable
//! from this external integration-test binary — the same "cannot be reused
//! directly … stays local" precedent `crate::test_support`'s own module doc
//! already documents for `FakeDbGateway`, applied here to a second fixture
//! of the identical shape.

use std::sync::{Arc, Mutex};

use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString,
    QUrl,
};

use pg_schema_core::layout::{LayoutSnapshot, LayoutStore, LayoutStoreError};

use ui::diagram_connector_model::qobject::DiagramConnectorModel;
use ui::diagram_layout_controller::qobject::DiagramLayoutController;
use ui::diagram_table_model::qobject::DiagramTableModel;
use ui::i18n::bridge_state::LanguageOverridePersister;
use ui::i18n::catalog::{CatalogRegistry, shipped_catalogs};
use ui::i18n::resolver::Resolver;
use ui::i18n::selector::LanguageOverride;
use ui::i18n_bridge::qobject::TranslationBridge;
use ui::qml_smoke_probe::qobject::QmlSmokeProbe;
use ui::qml_test_qobject_variant::qobject_to_qvariant;

/// A `LayoutStore` test double — see the module doc's "`FakeLayoutStore` is
/// local, not reused" section. Mirrors
/// `crate::diagram_layout_controller`'s own private fixture's shape,
/// trimmed to the two constructors this file's own two scenarios need (the
/// genuine-failure case is already covered at the Rust-only level by
/// `a_genuine_store_failure_never_panics_and_falls_back_to_an_empty_snapshot`
/// — this file's own concern, per plan.md's test-strategy row, is the QML
/// display wiring, not `LayoutStore::load`'s own error handling).
struct FakeLayoutStore {
    snapshot: LayoutSnapshot,
    recovery_warning: Mutex<Option<String>>,
}

impl FakeLayoutStore {
    fn ok() -> Self {
        Self {
            snapshot: LayoutSnapshot::new(),
            recovery_warning: Mutex::new(None),
        }
    }

    /// The recovered-corrupt-data case: `LayoutStore::load` still succeeds
    /// (`store.rs`'s own doc — a corrupt file is never surfaced as a `load`
    /// error), but a recovery warning is now pending, exactly as the real,
    /// future adapter would leave it.
    fn ok_with_recovery_warning(reason: &str) -> Self {
        Self {
            snapshot: LayoutSnapshot::new(),
            recovery_warning: Mutex::new(Some(reason.to_string())),
        }
    }
}

impl LayoutStore for FakeLayoutStore {
    fn load(&self) -> Result<LayoutSnapshot, LayoutStoreError> {
        Ok(self.snapshot.clone())
    }

    fn save(&self, _snapshot: &LayoutSnapshot) -> Result<(), LayoutStoreError> {
        Ok(())
    }

    fn take_recovery_warning(&self) -> Option<String> {
        self.recovery_warning.lock().unwrap().take()
    }

    fn has_recovery_warning(&self) -> bool {
        self.recovery_warning.lock().unwrap().is_some()
    }
}

/// See `crates/ui/tests/diagram_canvas_layout_mode_qml.rs`'s own
/// identically-shaped, identically-justified fixture.
struct NoopPersister;
impl LanguageOverridePersister for NoopPersister {
    fn persist(&self, _override_: &LanguageOverride) {}
}

fn configured_translation_bridge() -> cxx::UniquePtr<TranslationBridge> {
    let registry = Arc::new(CatalogRegistry::discover(&shipped_catalogs(), None));
    let resolver = Arc::new(Resolver::new());
    let persister: Arc<dyn LanguageOverridePersister> = Arc::new(NoopPersister);

    let mut bridge = TranslationBridge::new();
    bridge.pin_mut().configure(
        registry,
        resolver,
        LanguageOverride::Specific("en".to_string()),
        None,
        persister,
    );
    bridge
}

/// The wrapper document: mounts the real, shipped `DiagramCanvas.qml`
/// directly (never a `Loader` — `DiagramCanvas.qml` is always eagerly
/// instantiated wherever it is used today, that file's own module doc), then
/// records the real, rendered `recoveryWarningLabel`'s own `visible`/`text`
/// one real event-loop turn later — module doc's own "Why a `Timer` +
/// `app.exec()`" section.
const WRAPPER_QML: &str = r#"
import QtQuick
import PgSchema.ConnectionManagement 1.0

Window {
    id: root
    visible: true
    width: 800
    height: 600

    required property DiagramTableModel tableModel
    required property DiagramConnectorModel connectorModel
    required property DiagramLayoutController layoutController
    required property TranslationBridge translationBridge
    required property QmlSmokeProbe probe

    Timer {
        id: timeoutTimer
        interval: 5000
        running: true
        onTriggered: {
            root.probe.record("timed-out", "true");
            Qt.quit();
        }
    }

    DiagramCanvas {
        id: canvas
        tableModel: root.tableModel
        connectorModel: root.connectorModel
        layoutController: root.layoutController
        translationBridge: root.translationBridge
    }

    Timer {
        id: readTimer
        interval: 60
        running: true
        repeat: false
        onTriggered: {
            root.probe.record("recovery-label-visible", canvas.recoveryWarningLabel.visible ? "true" : "false");
            root.probe.record("recovery-label-text", canvas.recoveryWarningLabel.text);
            Qt.quit();
        }
    }
}
"#;

fn recorded(probe: &mut cxx::UniquePtr<QmlSmokeProbe>, key: &str) -> String {
    probe
        .pin_mut()
        .recorded(key)
        .unwrap_or_else(|| panic!("probe never recorded a value for {key:?}"))
}

#[test]
fn a_pending_recovery_warning_shows_in_the_real_label_and_a_clean_load_leaves_it_hidden() {
    // SAFETY: see `crates/ui/tests/workspace_recovery_warning_qml.rs`'s own
    // identical `QT_QPA_PLATFORM` note — one `#[test]` in this file, one
    // process under `cargo-nextest` (TESTING.md's primary runner)
    // regardless.
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }

    let mut app = QGuiApplication::new();
    let Some(app) = app.as_mut() else {
        panic!("QGuiApplication::new() returned a null pointer under the offscreen platform");
    };
    let mut app = app; // keep the application object alive and mutable for both scenarios below

    // --- Scenario 1: a pending recovery warning shows in the real label ---

    let mut table_model_corrupt = DiagramTableModel::new();
    let mut connector_model_corrupt = DiagramConnectorModel::new();
    let mut layout_controller_corrupt = DiagramLayoutController::new();
    let store_corrupt: Arc<dyn LayoutStore> = Arc::new(FakeLayoutStore::ok_with_recovery_warning(
        "layout.json was corrupt",
    ));
    layout_controller_corrupt
        .pin_mut()
        .configure_layout_store(store_corrupt);

    let mut translation_bridge_1 = configured_translation_bridge();
    let mut probe_1 = QmlSmokeProbe::new();

    let mut engine_1 = QQmlApplicationEngine::new();
    let Some(mut engine_1) = engine_1.as_mut() else {
        panic!("QQmlApplicationEngine::new() returned a null pointer");
    };

    let mut initial_properties_1 = QMap::<QMapPair_QString_QVariant>::default();
    initial_properties_1.insert(
        QString::from("tableModel"),
        qobject_to_qvariant(table_model_corrupt.pin_mut().upcast_pin()),
    );
    initial_properties_1.insert(
        QString::from("connectorModel"),
        qobject_to_qvariant(connector_model_corrupt.pin_mut().upcast_pin()),
    );
    initial_properties_1.insert(
        QString::from("layoutController"),
        qobject_to_qvariant(layout_controller_corrupt.pin_mut().upcast_pin()),
    );
    initial_properties_1.insert(
        QString::from("translationBridge"),
        qobject_to_qvariant(translation_bridge_1.pin_mut().upcast_pin()),
    );
    initial_properties_1.insert(
        QString::from("probe"),
        qobject_to_qvariant(probe_1.pin_mut().upcast_pin()),
    );
    engine_1
        .as_mut()
        .set_initial_properties(&initial_properties_1);

    let loaded_1 = Arc::new(Mutex::new(false));
    let loaded_1_flag = Arc::clone(&loaded_1);
    let _guard_1 = engine_1
        .as_mut()
        .on_object_created(move |_engine, qobject, _url| {
            *loaded_1_flag.lock().unwrap() = !qobject.is_null();
        });
    engine_1.as_mut().load_data(
        &QByteArray::from(WRAPPER_QML.as_bytes()),
        &QUrl::from("file:///diagram_canvas_recovery_warning_wrapper_1.qml"),
    );
    assert!(
        *loaded_1.lock().unwrap(),
        "the wrapper QML test document failed to load — see stderr above for the QML engine's \
         own diagnostic"
    );

    app.as_mut().exec();
    assert!(
        probe_1.pin_mut().recorded("timed-out").is_none(),
        "the single 60ms read timer must settle well within the 5s backstop"
    );

    assert_eq!(
        recorded(&mut probe_1, "recovery-label-visible"),
        "true",
        "a pending recovery warning must show in the real recoveryWarningLabel"
    );
    assert_eq!(
        recorded(&mut probe_1, "recovery-label-text"),
        "layout.json was corrupt",
        "the label's own text must be exactly the drained warning, not a placeholder"
    );

    // The real display path (`DiagramCanvas.qml`'s own
    // `Component.onCompleted`/`takeRecoveryWarning`) must already have run
    // synchronously as a side effect of construction — this proves the
    // warning was actually consumed by the real, one-shot display site, not
    // left pending forever.
    let second_read = layout_controller_corrupt.pin_mut().take_recovery_warning();
    assert!(
        second_read.is_empty(),
        "DiagramCanvas.qml's own Component.onCompleted must already have drained the warning by \
         the time the label is visible; got {second_read:?}"
    );

    // --- Scenario 2: no pending warning leaves the label hidden and empty -

    let mut table_model_clean = DiagramTableModel::new();
    let mut connector_model_clean = DiagramConnectorModel::new();
    let mut layout_controller_clean = DiagramLayoutController::new();
    let store_clean: Arc<dyn LayoutStore> = Arc::new(FakeLayoutStore::ok());
    layout_controller_clean
        .pin_mut()
        .configure_layout_store(store_clean);

    let mut translation_bridge_2 = configured_translation_bridge();
    let mut probe_2 = QmlSmokeProbe::new();

    let mut engine_2 = QQmlApplicationEngine::new();
    let Some(mut engine_2) = engine_2.as_mut() else {
        panic!("QQmlApplicationEngine::new() returned a null pointer");
    };

    let mut initial_properties_2 = QMap::<QMapPair_QString_QVariant>::default();
    initial_properties_2.insert(
        QString::from("tableModel"),
        qobject_to_qvariant(table_model_clean.pin_mut().upcast_pin()),
    );
    initial_properties_2.insert(
        QString::from("connectorModel"),
        qobject_to_qvariant(connector_model_clean.pin_mut().upcast_pin()),
    );
    initial_properties_2.insert(
        QString::from("layoutController"),
        qobject_to_qvariant(layout_controller_clean.pin_mut().upcast_pin()),
    );
    initial_properties_2.insert(
        QString::from("translationBridge"),
        qobject_to_qvariant(translation_bridge_2.pin_mut().upcast_pin()),
    );
    initial_properties_2.insert(
        QString::from("probe"),
        qobject_to_qvariant(probe_2.pin_mut().upcast_pin()),
    );
    engine_2
        .as_mut()
        .set_initial_properties(&initial_properties_2);

    let loaded_2 = Arc::new(Mutex::new(false));
    let loaded_2_flag = Arc::clone(&loaded_2);
    let _guard_2 = engine_2
        .as_mut()
        .on_object_created(move |_engine, qobject, _url| {
            *loaded_2_flag.lock().unwrap() = !qobject.is_null();
        });
    engine_2.as_mut().load_data(
        &QByteArray::from(WRAPPER_QML.as_bytes()),
        &QUrl::from("file:///diagram_canvas_recovery_warning_wrapper_2.qml"),
    );
    assert!(
        *loaded_2.lock().unwrap(),
        "the wrapper QML test document failed to load — see stderr above for the QML engine's \
         own diagnostic"
    );

    app.as_mut().exec();
    assert!(
        probe_2.pin_mut().recorded("timed-out").is_none(),
        "the single 60ms read timer must settle well within the 5s backstop"
    );

    assert_eq!(
        recorded(&mut probe_2, "recovery-label-visible"),
        "false",
        "with no pending recovery warning, the label must stay hidden -- no spurious display"
    );
    assert_eq!(recorded(&mut probe_2, "recovery-label-text"), "");
}
