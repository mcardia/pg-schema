//! Process entry and composition root: wires the UI, domain core, and
//! adapters together and owns the background tokio runtime (ADR-006).
//!
//! Startup order (see `composition`'s module doc for the full rationale):
//!
//! 1. [`telemetry::init`] — `tracing` subscriber and panic hook first, so
//!    every step below can log.
//! 2. [`composition::assemble`] — the concrete `SecretStore`/`DbGateway`/
//!    `Introspector` adapters plus the shared, empty `DefinitionsCollection`;
//!    the config store itself is built here, from the real XDG directory.
//! 3. `QGuiApplication` → `QQmlApplicationEngine` are constructed next
//!    (`docs/standards/CXX-QT.md`'s "Application entry" recipe, literal
//!    order), then the `PgSchema.ConnectionManagement` QObjects
//!    (`ui::definitions_model::qobject::DefinitionsModel`,
//!    `ui::connection_manager::qobject::ConnectionManagerBridge`) are
//!    constructed and `configure`d over the composition above; the schema
//!    tabs + entity tree bridge (`ui::workspace_model::qobject::WorkspaceModel`,
//!    `specs/reverse-engineering/tasks.md` task 22) is constructed next,
//!    with no `configure` call of its own (mirrors the undo-history
//!    bridge's own shape, below); the import wizard bridge
//!    (`ui::import_wizard::qobject::ImportWizardBridge`,
//!    `specs/reverse-engineering/tasks.md` task 21) is constructed and
//!    `configure`d right after, reusing
//!    `ConnectionManagerBridge::session_registry()`'s own `SessionRegistry`
//!    instance *and* `workspace_model`'s own `qt_thread()` handle — the
//!    hand-off `ui::import_wizard`'s own module doc names ("The genuine gap
//!    this task (22) closes"); and the undo-history bridge
//!    (`ui::undo_bridge::qobject::UndoHistoryBridge`,
//!    `specs/reverse-engineering/tasks.md` task 20) is constructed with no
//!    `configure` call of its own — see this file's own "The undo-history
//!    bridge" section further below. `DefinitionsModel::load` seeds the
//!    collection from disk; any
//!    corrupt-file recovery warning it finds (docs/reference/app-config.md)
//!    is read exactly once, later, by `ConnectionManager.qml`'s
//!    `Component.onCompleted` — `main()` itself never drains it (a prior
//!    revision did, which silently emptied the one-shot warning before
//!    QML's own read; the adapter already logs the same event once, at the
//!    handling site, `adapter-config`'s `recover_from_corrupt_file`).
//! 4. The i18n translation bridge (`specs/i18n/tasks.md` task 9,
//!    `ui::i18n_bridge::qobject::TranslationBridge`) is constructed and
//!    `configure`d alongside the two QObjects above: the shipped-catalog
//!    registry (`ui::i18n::catalog::shipped_catalogs`,
//!    `ui::i18n::catalog::CatalogRegistry::discover_from_xdg`) and a fresh
//!    `ui::i18n::resolver::Resolver` are built once here; the persisted
//!    override is loaded via `adapter_config::JsonLanguageOverrideStore`
//!    and mapped to `ui`'s own `LanguageOverride`
//!    ([`i18n_wiring::to_ui_override`], `docs/reference/app-config.md`'s
//!    "wiring boundary" for the two crates' enums); the real system locale
//!    is read via `ui::i18n_system_locale::detect_system_locale` — after
//!    `QGuiApplication::new()`, unlike the two steps above and below
//!    (`QLocale::system` is a `QtCore` call, but every other Qt-touching
//!    construction in this function already waits for the application
//!    object to exist first, and this seam is no exception). Settings-driven
//!    persistence is wired through [`i18n_wiring::ConfigLanguageOverridePersister`],
//!    which wraps the same `JsonLanguageOverrideStore`.
//!
//!    **Task 11 wires the `QEvent::LocaleChange` event filter**
//!    (`locale_change_filter::install_locale_change_event_filter`) on the
//!    application object, right after `translation_bridge` is `configure`d:
//!    a mid-session KDE/GNOME desktop locale change now reaches
//!    `TranslationBridge::refreshSystemLocale()` automatically, closing
//!    spec.md's "Live switching" FR (both of plan.md's two triggers —
//!    settings-driven since task 9, OS-driven since this task — are wired).
//!    `refresh_system_locale` itself was already fully implemented and
//!    unit-tested (`ui::i18n::bridge_state`'s own tests) before this task;
//!    only the OS-level *trigger* was missing, per the C4-recorded deferral
//!    task 9's own cascade left on this exact line. See
//!    `locale_change_filter`'s own module doc for the C++/cxx glue design
//!    and its synthetic-event (`QT_QPA_PLATFORM=offscreen`,
//!    `QCoreApplication::sendEvent`) test evidence — a live desktop locale
//!    change is the operator's manual walkthrough (this task's own
//!    manual-validation checklist), which this session cannot verify
//!    end-to-end.
//! 5. The four QObjects are handed to `main.qml`'s required properties via
//!    `set_initial_properties` (extended by the one FFI primitive the
//!    recipe does not provide out of the box — `qobject_variant`) →
//!    `load()`, guarded by the `objectCreated` signal so a failed QML load
//!    exits nonzero instead of running a windowless event loop → `exec()`.
//!    Wayland-only (ADR-013): no platform override is ever set here.
//!
//! ## The undo-history bridge (`specs/reverse-engineering/tasks.md` task 20)
//!
//! `ui::undo_bridge::qobject::UndoHistoryBridge` (`specs/undo-history/tasks.md`
//! task 5) is constructed alongside the three QObjects in step 5 above, with
//! no `configure` call: it needs no adapter injected at all —
//! `UndoHistoryBridgeRust` derives `Default` and is immediately usable the
//! moment `new()` returns (`crates/ui/src/undo_bridge.rs`'s own "No
//! `configure()` step" section), so there is no `composition::assemble`
//! dependency to thread through it. It is handed to `main.qml`'s
//! `undoHistoryBridge` required property exactly like the three QObjects
//! above, where the workspace shell (`specs/reverse-engineering/tasks.md`
//! task 20) mounts `UndoRedoController.qml` over it, registering the Edit
//! menu's undo/redo entries and their Ctrl+Z / Ctrl+Shift+Z shortcuts — the
//! mount point `UndoRedoController.qml`'s own module doc names explicitly
//! ("not yet mounted anywhere ... ready for that later mount point").
//!
//! Still open: nothing in this process calls `commit`/`reset_to_baseline`
//! yet — no feature landed so far produces a
//! `pg_schema_core::workspace_state::WorkspaceState` to hand `commit`, and
//! no successful sync exists yet to trigger `reset_to_baseline`
//! (ADR-011). Whichever composition wires model-editing's per-edit
//! `commit`, diagram-layout's move/arrangement-reset `commit`, and
//! live-sync's post-apply `reset_to_baseline` must reuse this *same*
//! `undo_history_bridge` instance (constructed once, here), not a second
//! one.
//!
//! Every one of those future calls **must run on the Qt thread**: `commit` and
//! `reset_to_baseline` are plain Rust methods, not `#[qinvokable]`s
//! (`crates/ui/src/undo_bridge.rs`'s own doc), and both mutate the bridge's
//! `#[qproperty]`s directly — docs/standards/CXX-QT.md's "Threading" rule
//! ("A QObject is touched only from the Qt thread. No exceptions.") applies
//! to them exactly as it does to every other QObject mutation in this crate.
//! A caller whose own completion runs on a background thread — live-sync's
//! tokio-runtime apply result is the concrete case (ADR-006) — must marshal
//! onto the Qt thread first via the `Threading` trait's `self.qt_thread()` /
//! `CxxQtThread::queue(...)`, the same pattern
//! `crates/ui/src/connection_manager.rs`'s own "Thread marshaling" section
//! already establishes for `DbGateway` completions, before calling either
//! method: calling them directly from a background thread is not safe.

mod composition;
mod i18n_wiring;
mod locale_change_filter;
mod qobject_variant;
mod telemetry;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Context;
use cxx_qt::Threading;
use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString, QUrl,
};

use adapter_config::{JsonDefinitionStore, JsonLanguageOverrideStore};
use ui::connection_manager::qobject::ConnectionManagerBridge;
use ui::definitions_model::qobject::DefinitionsModel;
use ui::i18n::bridge_state::LanguageOverridePersister;
use ui::i18n::catalog::CatalogRegistry;
use ui::i18n::resolver::Resolver;
use ui::i18n_bridge::qobject::TranslationBridge;
use ui::import_wizard::qobject::ImportWizardBridge;
use ui::undo_bridge::qobject::UndoHistoryBridge;
use ui::workspace_model::qobject::WorkspaceModel;

/// The application's root QML document: `crates/ui/qml/main.qml`, compiled
/// into the `PgSchema.ConnectionManagement` module's Qt-resource bundle by
/// `ui`'s own `build.rs`. The path mirrors the module's `qmldir` entry
/// exactly (`qml/main.qml`, preserving the source-relative `qml/` segment —
/// verified against the module's generated `qmldir`/`.qrc`, not guessed).
const MAIN_QML_URL: &str = "qrc:/qt/qml/PgSchema/ConnectionManagement/qml/main.qml";

fn main() -> anyhow::Result<()> {
    let _tracing_guard = telemetry::init()?;

    let definitions_store = JsonDefinitionStore::xdg()
        .context("failed to resolve the app-level XDG config directory")?;
    let composition = composition::assemble(Arc::new(definitions_store))
        .context("failed to assemble the composition root's adapters")?;

    // The i18n catalog registry/resolver/persisted-override load are all
    // plain, Qt-free work (`ui::i18n::catalog`/`resolver`/`selector`'s own
    // module docs: none of the three has a `cxx-qt`/`cxx` dependency) —
    // safe to build here, ahead of `QGuiApplication`, exactly like
    // `composition::assemble`'s own adapters above. Only the real system
    // locale (`QLocale::system`, via `ui::i18n_system_locale`) waits for
    // the application object below.
    let language_override_store = JsonLanguageOverrideStore::xdg().context(
        "failed to resolve the app-level XDG config directory for the language override",
    )?;
    let initial_language_override = i18n_wiring::to_ui_override(
        language_override_store
            .load()
            .context("failed to load the persisted language override")?,
    );
    let catalog_registry = Arc::new(CatalogRegistry::discover_from_xdg(
        &ui::i18n::catalog::shipped_catalogs(),
    ));
    let resolver = Arc::new(Resolver::new());
    let language_override_persister: Arc<dyn LanguageOverridePersister> = Arc::new(
        i18n_wiring::ConfigLanguageOverridePersister::new(language_override_store),
    );

    // `QGuiApplication`/`QQmlApplicationEngine` constructed first, matching
    // docs/standards/CXX-QT.md's "Application entry" recipe literally
    // (cascade review finding 2) — ahead of the two QObjects below, even
    // though neither actually touches Qt thread/platform state at
    // construction (`ConnectionManagerBridge` only captures its Qt thread
    // handle lazily, inside `test_connection`/`connect_session`, which QML
    // invokes only after `exec()` is already running; `DefinitionsModel`
    // never captures one at all).
    let mut app = QGuiApplication::new();
    let mut engine = QQmlApplicationEngine::new();
    let Some(mut app) = app.as_mut() else {
        tracing::error!("QGuiApplication::new() returned a null pointer; cannot start the UI");
        anyhow::bail!("failed to construct QGuiApplication");
    };
    let Some(mut engine) = engine.as_mut() else {
        tracing::error!(
            "QQmlApplicationEngine::new() returned a null pointer; cannot start the UI"
        );
        anyhow::bail!("failed to construct QQmlApplicationEngine");
    };

    // Construct and configure the two `#[qml_element]` QObjects — before
    // Qt ever loads QML, per each type's own "Configuring before use"
    // module doc (`crates/ui/src/definitions_model.rs`,
    // `crates/ui/src/connection_manager.rs`).
    let mut definitions_model = DefinitionsModel::new();
    definitions_model.pin_mut().configure(
        Arc::clone(&composition.secrets),
        Arc::clone(&composition.definitions_store),
        Arc::clone(&composition.definitions),
    );
    definitions_model.pin_mut().load();
    // No `take_recovery_warning()` call here: `ConnectionManager.qml`'s
    // `Component.onCompleted` is the sole, *first* consumer of the
    // one-shot warning (cascade review finding 1 — `main()` draining it
    // here left the QML banner permanently empty; the adapter already logs
    // the same recovery event once, at the handling site,
    // `adapter-config`'s `recover_from_corrupt_file`, so no log is lost by
    // removing this call — docs/standards/logging-errors.md's "log once,
    // at the handling site" rule).

    let mut connection_manager_bridge = ConnectionManagerBridge::new();
    connection_manager_bridge.pin_mut().configure(
        Arc::clone(&composition.gateway),
        Arc::clone(&composition.definitions),
        Arc::clone(&composition.secrets),
    );

    // The schema tabs + entity tree bridge (`specs/reverse-engineering/
    // tasks.md` task 22): constructed before `import_wizard_bridge` below,
    // so its own `qt_thread()` handle already exists to hand over. No
    // `configure()` call — `ui::workspace_model`'s own "No `configure()`
    // step" doc.
    let mut workspace_model = WorkspaceModel::new();

    // The import wizard bridge (`specs/reverse-engineering/tasks.md` task
    // 21): reuses the exact `SessionRegistry` instance
    // `connection_manager_bridge` itself connects sessions into
    // (`ConnectionManagerBridge::session_registry`'s own doc) — constructed
    // only after the call above, so that registry already exists to hand
    // over. No second, parallel session-tracking mechanism is created.
    // `workspace_model.qt_thread()` (task 22) is what lets a successful
    // import's real model reach the sibling `WorkspaceModel` bridge —
    // `ui::import_wizard`'s own module doc, "The genuine gap this task
    // (22) closes."
    let mut import_wizard_bridge = ImportWizardBridge::new();
    import_wizard_bridge.pin_mut().configure(
        Arc::clone(&composition.introspector),
        connection_manager_bridge.session_registry(),
        workspace_model.pin_mut().qt_thread(),
    );

    // The undo-history bridge (`specs/reverse-engineering/tasks.md` task
    // 20): no `configure` call, no adapter — see this file's own module doc,
    // "The undo-history bridge" section, for why. The workspace shell
    // (`crates/ui/qml/main.qml`) mounts `UndoRedoController.qml` over this
    // same instance via its `undoHistoryBridge` required property below.
    let mut undo_history_bridge = UndoHistoryBridge::new();

    // The real system locale (`QLocale::system().bcp47Name()`) is read only
    // now, after `QGuiApplication::new()` above has run — every other
    // Qt-touching step in this function waits for the application object
    // first, and this seam is no exception (see this file's own module doc,
    // step 3.5).
    let detected_locale = ui::i18n_system_locale::detect_system_locale();
    let mut translation_bridge = TranslationBridge::new();
    translation_bridge.pin_mut().configure(
        catalog_registry,
        resolver,
        initial_language_override,
        detected_locale,
        language_override_persister,
    );
    // The `QEvent::LocaleChange` event filter (task 11 of
    // `specs/i18n/tasks.md`): installed on the application object itself,
    // once, right after `translation_bridge` is configured, so a
    // mid-session KDE/GNOME desktop locale change calls
    // `refreshSystemLocale()` automatically — see this file's own module
    // doc, step 3.5, and `locale_change_filter`'s own module doc for the
    // full design.
    locale_change_filter::install_locale_change_event_filter(
        app.as_mut().upcast_pin(),
        translation_bridge.pin_mut().upcast_pin(),
    );

    let mut initial_properties = QMap::<QMapPair_QString_QVariant>::default();
    initial_properties.insert(
        QString::from("definitionsModel"),
        qobject_variant::qobject_to_qvariant(definitions_model.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("connectionManagerBridge"),
        qobject_variant::qobject_to_qvariant(connection_manager_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("translationBridge"),
        qobject_variant::qobject_to_qvariant(translation_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("undoHistoryBridge"),
        qobject_variant::qobject_to_qvariant(undo_history_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("importWizardBridge"),
        qobject_variant::qobject_to_qvariant(import_wizard_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("workspaceModel"),
        qobject_variant::qobject_to_qvariant(workspace_model.pin_mut().upcast_pin()),
    );
    // `set_initial_properties`/`load` both take `self: Pin<&mut Self>` by
    // value — `Pin::as_mut` reborrows rather than moving `engine` out from
    // under the next call (`Pin<&mut T>` is not `Copy`).
    engine.as_mut().set_initial_properties(&initial_properties);

    // `objectCreated` fires synchronously (the root document is a local
    // qrc resource, not a network one) with a null pointer whenever
    // `load()` failed to instantiate anything — a bad resource path, a
    // QML syntax error, or an unsatisfied `required property`. Guarding on
    // it turns a silent, windowless `exec()` into an actionable, nonzero
    // exit (cascade review finding 3 / missed item 1); `cxx-qt-lib` does
    // not expose `rootObjects()`, so this signal is the available handle.
    let root_object_created = Arc::new(AtomicBool::new(false));
    let root_object_created_flag = Arc::clone(&root_object_created);
    let _object_created_guard = engine
        .as_mut()
        .on_object_created(move |_engine, qobject, _url| {
            root_object_created_flag.store(!qobject.is_null(), Ordering::SeqCst);
        });

    engine.as_mut().load(&QUrl::from(MAIN_QML_URL));

    if !root_object_created.load(Ordering::SeqCst) {
        tracing::error!(
            url = MAIN_QML_URL,
            "failed to load the root QML document; see stderr above for the QML engine's own diagnostic",
        );
        anyhow::bail!("failed to load the root QML document at {MAIN_QML_URL}");
    }

    app.exec();

    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn workspace_test_harness_runs() {
        assert_eq!(2 + 2, 4);
    }
}
