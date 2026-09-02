//! The composition root's own testable seam
//! (`specs/reverse-engineering/tasks.md` task 23): [`bootstrap`] performs
//! every step `crate::main`'s own former inline body used to run — from
//! [`crate::telemetry::init`] through `QQmlApplicationEngine::load()`,
//! guarded by the `objectCreated` signal — and stops there, returning a
//! [`Bootstrap`] that owns every adapter, bridge, and Qt object the running
//! process needs for the rest of its life. `crate::main`'s own thin body
//! is now just `bootstrap()?` followed by the one remaining step this
//! function deliberately does not perform: the blocking
//! `QGuiApplication::exec()` call. A `#[test]` in `crates/app/tests/` can
//! therefore call [`bootstrap`] directly — driving the real, fully-wired
//! production composition (every adapter, no fakes) up to a real,
//! observable "loaded and ready" point — without ever entering the
//! blocking event loop itself, exactly the seam task 23's own brief asks
//! for. `crates/app/tests/cold_start_integration.rs` measures elapsed time
//! across exactly this function to prove docs/prd.md:272's "cold start
//! under 2 s" hypothesis; `crates/app/tests/end_to_end_smoke_integration.rs`
//! calls it to obtain the real, live bridges a Docker-backed import then
//! drives further. See each file's own module doc for how it uses the
//! returned [`Bootstrap`].
//!
//! ## Startup order
//!
//! 1. [`crate::telemetry::init`] — the `tracing` subscriber and panic hook
//!    first, so every step below can log.
//! 2. [`crate::composition::assemble`] — the concrete `SecretStore`/
//!    `DbGateway`/`Introspector` adapters plus the shared, empty
//!    `DefinitionsCollection`; the config store itself is built here, from
//!    the real XDG directory.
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
//!    `Component.onCompleted` — this function never drains it (a prior
//!    revision of `main()` did, which silently emptied the one-shot warning
//!    before QML's own read; the adapter already logs the same event once,
//!    at the handling site, `adapter-config`'s `recover_from_corrupt_file`).
//! 4. The i18n translation bridge (`specs/i18n/tasks.md` task 9,
//!    `ui::i18n_bridge::qobject::TranslationBridge`) is constructed and
//!    `configure`d alongside the two QObjects above: the shipped-catalog
//!    registry (`ui::i18n::catalog::shipped_catalogs`,
//!    `ui::i18n::catalog::CatalogRegistry::discover_from_xdg`) and a fresh
//!    `ui::i18n::resolver::Resolver` are built once here; the persisted
//!    override is loaded via `adapter_config::JsonLanguageOverrideStore`
//!    and mapped to `ui`'s own `LanguageOverride`
//!    ([`crate::i18n_wiring::to_ui_override`], `docs/reference/app-config.md`'s
//!    "wiring boundary" for the two crates' enums); the real system locale
//!    is read via `ui::i18n_system_locale::detect_system_locale` — after
//!    `QGuiApplication::new()`, unlike the two steps above and below
//!    (`QLocale::system` is a `QtCore` call, but every other Qt-touching
//!    construction in this function already waits for the application
//!    object to exist first, and this seam is no exception). Settings-driven
//!    persistence is wired through
//!    [`crate::i18n_wiring::ConfigLanguageOverridePersister`], which wraps
//!    the same `JsonLanguageOverrideStore`.
//!
//!    The `QEvent::LocaleChange` event filter
//!    (`locale_change_filter::install_locale_change_event_filter`) is
//!    wired on the application object, right after `translation_bridge` is
//!    `configure`d: a mid-session KDE/GNOME desktop locale change reaches
//!    `TranslationBridge::refreshSystemLocale()` automatically, closing
//!    spec.md's "Live switching" FR (both of plan.md's two triggers —
//!    settings-driven since task 9, OS-driven since task 11 — are wired).
//!    See `crate::locale_change_filter`'s own module doc for the C++/cxx
//!    glue design and its synthetic-event test evidence.
//! 5. The five QObjects are handed to `main.qml`'s required properties via
//!    `set_initial_properties` (extended by the one FFI primitive the
//!    recipe does not provide out of the box — `qobject_variant`) →
//!    `load()`, guarded by the `objectCreated` signal so a failed QML load
//!    returns `Err` instead of leaving a windowless engine for `main()` to
//!    hand `exec()` — Wayland-only (ADR-013): no platform override is ever
//!    set here.
//!
//! `main()` itself performs the one remaining step this function
//! deliberately excludes: `bootstrap.app.pin_mut().exec()`, the blocking
//! Qt event loop.
//!
//! ## The undo-history bridge (`specs/reverse-engineering/tasks.md` task 20)
//!
//! `ui::undo_bridge::qobject::UndoHistoryBridge` (`specs/undo-history/tasks.md`
//! task 5) is constructed alongside the other QObjects in step 5 above,
//! with no `configure` call: it needs no adapter injected at all —
//! `UndoHistoryBridgeRust` derives `Default` and is immediately usable the
//! moment `new()` returns (`crates/ui/src/undo_bridge.rs`'s own "No
//! `configure()` step" section), so there is no `composition::assemble`
//! dependency to thread through it. It is handed to `main.qml`'s
//! `undoHistoryBridge` required property exactly like the other QObjects
//! above, where the workspace shell (`specs/reverse-engineering/tasks.md`
//! task 20) mounts `UndoRedoController.qml` over it, registering the Edit
//! menu's undo/redo entries and their Ctrl+Z / Ctrl+Shift+Z shortcuts.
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
//! Every one of those future calls **must run on the Qt thread**: `commit`
//! and `reset_to_baseline` are plain Rust methods, not `#[qinvokable]`s
//! (`crates/ui/src/undo_bridge.rs`'s own doc), and both mutate the bridge's
//! `#[qproperty]`s directly — docs/standards/CXX-QT.md's "Threading" rule
//! ("A QObject is touched only from the Qt thread. No exceptions.") applies
//! to them exactly as it does to every other QObject mutation in this
//! crate. A caller whose own completion runs on a background thread —
//! live-sync's tokio-runtime apply result is the concrete case (ADR-006) —
//! must marshal onto the Qt thread first via the `Threading` trait's
//! `self.qt_thread()` / `CxxQtThread::queue(...)`, the same pattern
//! `crates/ui/src/connection_manager.rs`'s own "Thread marshaling" section
//! already establishes for `DbGateway` completions, before calling either
//! method: calling them directly from a background thread is not safe.
//!
//! ## `Bootstrap`'s own field order versus the original drop order
//!
//! `main()`'s pre-task-23 body dropped every local it declared in reverse
//! declaration order (ordinary Rust local-variable semantics) once
//! `app.exec()` returned and the function itself ended. Rust struct fields
//! drop in the *opposite* sense — forward, top to bottom, never reversed —
//! so [`Bootstrap`]'s field order cannot reproduce that original sequence
//! verbatim; the two drop mechanisms are not interchangeable, and an
//! earlier revision of this doc claimed otherwise. What the shipped field
//! order actually guarantees, verified live against the original
//! construction order (this module doc's own numbered "Startup order"
//! list):
//!
//! - The `engine`/`app`/`composition`/`tracing_guard` tail — declared last,
//!   in that order, after the six bridge fields — happens to land in the
//!   same relative sequence the original locals' reverse-declaration drop
//!   produced: `engine`, then `app`, then `composition`, then
//!   `tracing_guard`, either way.
//! - The six bridge fields (`definitions_model`, `connection_manager_bridge`,
//!   `workspace_model`, `import_wizard_bridge`, `undo_history_bridge`,
//!   `translation_bridge`) drop among *themselves* in exactly the reverse
//!   of their original relative drop order — not a match, its mirror
//!   image.
//!
//! The reversal among the six bridges has no behavioral consequence today:
//! no `Drop` impl on any of them reads or otherwise touches another one
//! during teardown, so the relative order they drop in does not currently
//! matter. It would matter the moment a future `Drop` impl on one of them
//! assumed another was still alive at that point — worth re-checking
//! against this section if that ever changes.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Context;
use cxx_qt::Threading;
use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString, QUrl,
};
use tracing_appender::non_blocking::WorkerGuard;

use adapter_config::{JsonDefinitionStore, JsonLanguageOverrideStore};
use pg_schema_core::editing::EditOperationService;
use pg_schema_core::layout::LayoutSnapshot;
use pg_schema_core::workspace_state::WorkspaceState;
use ui::connection_manager::qobject::ConnectionManagerBridge;
use ui::definitions_model::qobject::DefinitionsModel;
use ui::edit_session_bridge::qobject::EditSessionBridge;
use ui::i18n::bridge_state::LanguageOverridePersister;
use ui::i18n::catalog::CatalogRegistry;
use ui::i18n::resolver::Resolver;
use ui::i18n_bridge::qobject::TranslationBridge;
use ui::import_wizard::qobject::ImportWizardBridge;
use ui::project_bridge::qobject::ProjectBridge;
use ui::undo_bridge::qobject::UndoHistoryBridge;
use ui::workspace_model::qobject::WorkspaceModel;

use crate::composition::{self, Composition};
use crate::project_service::WorkingProject;
use crate::project_wiring::{ProjectServicePort, RecentProjectsPort};
use crate::recent_projects::RecentProjects;
use crate::{i18n_wiring, locale_change_filter, qobject_variant, telemetry};

/// The application's root QML document: `crates/ui/qml/main.qml`, compiled
/// into the `PgSchema.ConnectionManagement` module's Qt-resource bundle by
/// `ui`'s own `build.rs`. The path mirrors the module's `qmldir` entry
/// exactly (`qml/main.qml`, preserving the source-relative `qml/` segment —
/// verified against the module's generated `qmldir`/`.qrc`, not guessed).
const MAIN_QML_URL: &str = "qrc:/qt/qml/PgSchema/ConnectionManagement/qml/main.qml";

/// Everything [`bootstrap`] builds, kept alive for the rest of the
/// process's life. `main()` only ever reads `app` back out of this (to call
/// `.exec()`); every other field exists so the objects it owns are not
/// dropped the moment [`bootstrap`] returns — QML's required properties
/// hold non-owning references into every bridge below, so each one must
/// outlive the `QQmlApplicationEngine` that loaded them. A `#[test]` reads
/// whichever fields its own scenario needs directly (module doc's own
/// per-file pointers). See the module doc's own "field order versus the
/// original drop order" section for what the fields' declared sequence
/// actually guarantees relative to construction order.
pub struct Bootstrap {
    pub definitions_model: cxx::UniquePtr<DefinitionsModel>,
    pub connection_manager_bridge: cxx::UniquePtr<ConnectionManagerBridge>,
    pub workspace_model: cxx::UniquePtr<WorkspaceModel>,
    pub edit_session_bridge: cxx::UniquePtr<EditSessionBridge>,
    pub import_wizard_bridge: cxx::UniquePtr<ImportWizardBridge>,
    pub undo_history_bridge: cxx::UniquePtr<UndoHistoryBridge>,
    pub project_bridge: cxx::UniquePtr<ProjectBridge>,
    pub translation_bridge: cxx::UniquePtr<TranslationBridge>,
    pub engine: cxx::UniquePtr<QQmlApplicationEngine>,
    pub app: cxx::UniquePtr<QGuiApplication>,
    /// Every adapter [`composition::assemble`] built — `crates/app/tests/
    /// end_to_end_smoke_integration.rs` reuses `composition.gateway` to open
    /// a real session against a disposable container, exactly the adapter
    /// instance the bridges above were themselves `configure`d with (no
    /// second, parallel gateway instance).
    pub composition: Composition,
    /// Kept alive only for its `Drop` side effect (flushing the rotating
    /// log file's background writer thread) — never read. Declared last so
    /// it drops last, after every step above has had its own chance to log
    /// during teardown (`crate::telemetry::init`'s own doc).
    pub tracing_guard: WorkerGuard,
}

/// Runs every step `crate::main`'s own former inline body ran, from
/// [`telemetry::init`] through the guarded `QQmlApplicationEngine::load()`
/// — stopping short of the blocking `QGuiApplication::exec()` call, which
/// stays in `crate::main` (production) or is skipped entirely (a test that
/// only needs the loaded-and-ready state, `crates/app/tests/
/// cold_start_integration.rs`) or driven manually by the caller
/// (`crates/app/tests/end_to_end_smoke_integration.rs`, which still calls
/// `bootstrap.app.pin_mut().exec()` itself once it has wired its own
/// additional real-import scenario over the returned bridges). See the
/// module doc for the full startup-order rationale.
pub fn bootstrap() -> anyhow::Result<Bootstrap> {
    let tracing_guard = telemetry::init()?;

    let definitions_store = JsonDefinitionStore::xdg()
        .context("failed to resolve the app-level XDG config directory")?;
    let composition = composition::assemble(Arc::new(definitions_store))
        .context("failed to assemble the composition root's adapters")?;

    // The i18n catalog registry/resolver/persisted-override load are all
    // plain, Qt-free work (`ui::i18n::catalog`/`resolver`/`selector`'s own
    // module docs: none of the three has a `cxx-qt`/`cxx` dependency) --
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
    // docs/standards/CXX-QT.md's "Application entry" recipe literally --
    // ahead of the QObjects below, even though none of them actually
    // touches Qt thread/platform state at construction.
    //
    // `app_pin`/`engine_pin`, not a `main()`-style same-name shadow: this
    // function must still hand back the *owned* `app`/`engine`
    // `UniquePtr`s inside `Bootstrap` once it returns, which a same-name
    // shadow (borrowing from, and hiding, the very binding it would need to
    // move out of at the end) cannot do.
    let mut app = QGuiApplication::new();
    let mut engine = QQmlApplicationEngine::new();
    let Some(mut app_pin) = app.as_mut() else {
        tracing::error!("QGuiApplication::new() returned a null pointer; cannot start the UI");
        anyhow::bail!("failed to construct QGuiApplication");
    };
    let Some(mut engine_pin) = engine.as_mut() else {
        tracing::error!(
            "QQmlApplicationEngine::new() returned a null pointer; cannot start the UI"
        );
        anyhow::bail!("failed to construct QQmlApplicationEngine");
    };

    // Construct and configure the two `#[qml_element]` QObjects -- before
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
    // one-shot warning -- see the module doc above.

    let mut connection_manager_bridge = ConnectionManagerBridge::new();
    connection_manager_bridge.pin_mut().configure(
        Arc::clone(&composition.gateway),
        Arc::clone(&composition.definitions),
        Arc::clone(&composition.secrets),
    );

    // The schema tabs + entity tree bridge (`specs/reverse-engineering/
    // tasks.md` task 22): constructed before `import_wizard_bridge` below,
    // so its own `qt_thread()` handle already exists to hand over. No
    // `configure()` call for the tree/tab surface itself -- `ui::workspace_model`'s
    // own "No `configure()` step" doc.
    let mut workspace_model = WorkspaceModel::new();

    // `specs/diagram-layout/tasks.md` task 24: wires `workspace_model`'s own
    // per-schema diagram-tab construction (`ui::workspace_model`'s own "Task
    // 24" module-doc section) to the real `layout_jobs::LayoutJobRunner`
    // already sitting on `composition` (task 18) -- the same wrapping idiom
    // `crate::composition`'s own
    // `layout_job_runner_delivers_a_real_diagram_layout_outcome_through_submit_layout_job`
    // test and `crates/app/tests/diagram_layout_end_to_end_smoke_integration.rs`'s
    // own `real_submitter` helper already establish: `Arc::clone(&composition.layout_jobs)`,
    // wrapped as `Arc::new(move |compute, on_complete| layout_jobs.submit(compute, on_complete))`.
    // From this point on, every real import's own `WorkspaceModel::set_model`
    // call builds a real, `configure`d, `load_graph`-loaded
    // `DiagramLayoutController`/`DiagramTableModel`/`DiagramConnectorModel`
    // triple per schema -- reachable from QML via `qml/SchemaWorkspace.qml`'s
    // own per-tab `Loader`, which calls `workspaceModel.diagramLayoutControllerFor(...)`/
    // `diagramTableModelFor(...)`/`diagramConnectorModelFor(...)`.
    {
        let layout_jobs = Arc::clone(&composition.layout_jobs);
        let diagram_layout_submitter: ui::diagram_canvas_state::LayoutJobSubmitter =
            Arc::new(move |compute, on_complete| layout_jobs.submit(compute, on_complete));
        workspace_model
            .pin_mut()
            .configure_diagram_layout(diagram_layout_submitter);
    }

    // The edit-session bridge (`specs/model-editing/tasks.md` task 22):
    // constructed after `workspace_model` so both `qt_thread()` handles
    // exist to cross-wire. `configure_workspace` lets a confirmed create
    // of a diagram-visible node call `WorkspaceModel::place_new_nodes`
    // (FR-003). The binder on `workspace_model` rebinds this session to
    // whatever schemas and extensions `set_model` just retained (import
    // and project load), without `workspace_model` depending on this type.
    let mut edit_session_bridge = EditSessionBridge::new();
    {
        let session_thread = edit_session_bridge.pin_mut().qt_thread();
        workspace_model
            .pin_mut()
            .configure_edit_session_binder(Arc::new(move |schemas, extensions| {
                let _ = session_thread.queue(move |mut session| {
                    session
                        .as_mut()
                        .bind_service(EditOperationService::new(schemas, extensions));
                });
            }));
    }
    edit_session_bridge
        .pin_mut()
        .configure_workspace(workspace_model.pin_mut().qt_thread());

    // The import wizard bridge (`specs/reverse-engineering/tasks.md` task
    // 21): reuses the exact `SessionRegistry` instance
    // `connection_manager_bridge` itself connects sessions into
    // (`ConnectionManagerBridge::session_registry`'s own doc) -- constructed
    // only after the call above, so that registry already exists to hand
    // over. No second, parallel session-tracking mechanism is created.
    let mut import_wizard_bridge = ImportWizardBridge::new();
    import_wizard_bridge.pin_mut().configure(
        Arc::clone(&composition.introspector),
        connection_manager_bridge.session_registry(),
        workspace_model.pin_mut().qt_thread(),
    );

    // The undo-history bridge (`specs/reverse-engineering/tasks.md` task
    // 20): no `configure` call, no adapter -- see the module doc's own "The
    // undo-history bridge" section.
    let mut undo_history_bridge = UndoHistoryBridge::new();
    let workspace_slot = Arc::new(Mutex::new(WorkspaceState::new()));
    undo_history_bridge
        .pin_mut()
        .share_current_workspace(Arc::clone(&workspace_slot));

    let recents = Arc::new(
        RecentProjects::xdg()
            .context("failed to resolve the recent-projects XDG config directory")?,
    );
    let layout_cell = Arc::new(Mutex::new(LayoutSnapshot::new()));
    workspace_model
        .pin_mut()
        .configure_layout_cell(Arc::clone(&layout_cell));

    let mut project_bridge = ProjectBridge::new();
    project_bridge.pin_mut().configure(
        Arc::new(ProjectServicePort::new(Arc::clone(&composition.project))),
        Arc::new(RecentProjectsPort::new(Arc::clone(&recents))),
        workspace_slot,
        workspace_model.pin_mut().qt_thread(),
    );
    project_bridge.pin_mut().configure_layout_cell(layout_cell);
    project_bridge
        .pin_mut()
        .configure_undo(undo_history_bridge.pin_mut().qt_thread());

    {
        let project = Arc::clone(&composition.project);
        let project_thread = project_bridge.pin_mut().qt_thread();
        import_wizard_bridge
            .pin_mut()
            .configure_imported_project_sink(Arc::new(move |schemas, extensions| {
                project.set_working(WorkingProject::new(
                    schemas,
                    extensions,
                    LayoutSnapshot::new(),
                ));
                let _ = project_thread.queue(|bridge| {
                    bridge.notify_imported();
                });
            }));
    }

    // The real system locale (`QLocale::system().bcp47Name()`) is read only
    // now, after `QGuiApplication::new()` above has run.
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
    // once, right after `translation_bridge` is configured.
    locale_change_filter::install_locale_change_event_filter(
        app_pin.as_mut().upcast_pin(),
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
    initial_properties.insert(
        QString::from("editSessionBridge"),
        qobject_variant::qobject_to_qvariant(edit_session_bridge.pin_mut().upcast_pin()),
    );
    initial_properties.insert(
        QString::from("projectBridge"),
        qobject_variant::qobject_to_qvariant(project_bridge.pin_mut().upcast_pin()),
    );
    engine_pin
        .as_mut()
        .set_initial_properties(&initial_properties);

    // `objectCreated` fires synchronously (the root document is a local
    // qrc resource, not a network one) with a null pointer whenever
    // `load()` failed to instantiate anything -- a bad resource path, a
    // QML syntax error, or an unsatisfied `required property`. Guarding on
    // it turns a silent, windowless `exec()` into an actionable `Err`;
    // `cxx-qt-lib` does not expose `rootObjects()`, so this signal is the
    // available handle. Scoped so the connection (and its captured `Arc`
    // clone) drop as soon as this function has read the flag -- `load()`
    // is called exactly once, so nothing needs the connection to outlive
    // this check.
    let root_object_created = Arc::new(AtomicBool::new(false));
    {
        let root_object_created_flag = Arc::clone(&root_object_created);
        let _object_created_guard =
            engine_pin
                .as_mut()
                .on_object_created(move |_engine, qobject, _url| {
                    root_object_created_flag.store(!qobject.is_null(), Ordering::SeqCst);
                });
        engine_pin.as_mut().load(&QUrl::from(MAIN_QML_URL));
    }

    if !root_object_created.load(Ordering::SeqCst) {
        tracing::error!(
            url = MAIN_QML_URL,
            "failed to load the root QML document; see stderr above for the QML engine's own diagnostic",
        );
        anyhow::bail!("failed to load the root QML document at {MAIN_QML_URL}");
    }

    Ok(Bootstrap {
        definitions_model,
        connection_manager_bridge,
        workspace_model,
        edit_session_bridge,
        import_wizard_bridge,
        undo_history_bridge,
        project_bridge,
        translation_bridge,
        engine,
        app,
        composition,
        tracing_guard,
    })
}
