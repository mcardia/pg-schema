//! Process entry and composition root: wires the UI, domain core, and
//! adapters together and owns the background tokio runtime (ADR-006).
//!
//! Startup order (see `composition`'s module doc for the full rationale):
//!
//! 1. [`telemetry::init`] — `tracing` subscriber and panic hook first, so
//!    every step below can log.
//! 2. [`composition::assemble`] — the concrete `SecretStore`/`DbGateway`
//!    adapters plus the shared, empty `DefinitionsCollection`; the config
//!    store itself is built here, from the real XDG directory.
//! 3. `QGuiApplication` → `QQmlApplicationEngine` are constructed next
//!    (`docs/standards/CXX-QT.md`'s "Application entry" recipe, literal
//!    order), then the two `PgSchema.ConnectionManagement` QObjects
//!    (`ui::definitions_model::qobject::DefinitionsModel`,
//!    `ui::connection_manager::qobject::ConnectionManagerBridge`) are
//!    constructed and `configure`d over the composition above.
//!    `DefinitionsModel::load` seeds the collection from disk; any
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
//! 5. The three QObjects are handed to `main.qml`'s required properties via
//!    `set_initial_properties` (extended by the one FFI primitive the
//!    recipe does not provide out of the box — `qobject_variant`) →
//!    `load()`, guarded by the `objectCreated` signal so a failed QML load
//!    exits nonzero instead of running a windowless event loop → `exec()`.
//!    Wayland-only (ADR-013): no platform override is ever set here.
//!
//! ## Deferred: the undo-history bridge (`specs/undo-history/tasks.md` task 7)
//!
//! `ui::undo_bridge::qobject::UndoHistoryBridge` (task 5) is deliberately
//! **not** constructed here yet, unlike the three QObjects in step 5 above.
//! It differs from them in two ways: it needs no adapter injected at all —
//! `UndoHistoryBridgeRust` derives `Default` and is immediately usable the
//! moment `new()` returns (`crates/ui/src/undo_bridge.rs`'s own "No
//! `configure()` step" section), so there is no `composition::assemble`
//! dependency to thread through it — and, more to the point, it has no
//! consumer today: `main.qml` is the connection-management shell (no Edit
//! menu, no workspace shell), `UndoRedoController.qml` (task 6) is a
//! self-contained component its own task line leaves unmounted "until the
//! workspace shell lands" with reverse-engineering, and no feature yet
//! produces a `pg_schema_core::workspace_state::WorkspaceState` to hand its
//! `commit`. Constructing the QObject here with nothing to pass it to or
//! read it back from would be dead weight — a `required property` on
//! `main.qml` that nothing binds — so this task records the integration
//! point instead of inventing a consumer for it.
//!
//! When reverse-engineering's workspace shell lands, its composition root
//! must: construct `UndoHistoryBridge::new()` here, alongside the three
//! QObjects above; hand it to the workspace shell's root QML via a new
//! `required property`, through `set_initial_properties` exactly like the
//! three above; and hand that *same* instance to whichever composition wires
//! model-editing's per-edit `commit`, diagram-layout's move/arrangement-reset
//! `commit`, and live-sync's post-apply `reset_to_baseline` (ADR-011).
//!
//! Every one of those calls **must run on the Qt thread**: `commit` and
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
