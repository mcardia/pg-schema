//! The composition root's testable seam: constructs the concrete adapters
//! behind `pg_schema_core`'s three ports and the shared, still-empty
//! `DefinitionsCollection` — everything `main()` needs before it ever
//! touches Qt (docs/standards/CXX-QT.md's "Application entry" recipe runs
//! only after this succeeds). Kept free of `cxx-qt`/Qt entirely so it stays
//! unit-testable as plain Rust (docs/standards/TESTING.md), unlike the
//! `DefinitionsModel`/`ConnectionManagerBridge` QObjects `main()` builds
//! next: this project's own precedent (`crates/ui`'s test suite never
//! constructs a real `#[qobject]` instance in a `#[test]`, deferring that to
//! the Qt Quick Test harness — `crates/ui/src/definitions_model.rs`'s own
//! module doc) keeps real QObject construction out of the fast, headless
//! unit tier `assemble`'s own tests belong to. The exception is this
//! module's own recovery-warning tests, which deliberately *do* construct
//! the real `DefinitionsModel` QObject:
//!
//! - `definitions_model_surfaces_the_recovery_warning_to_its_first_caller_only`
//!   is a regression fence for a bug the cascade review caught: an earlier
//!   revision of `main()` called `take_recovery_warning()` itself right
//!   after `load()`, which silently drained the one-shot warning before
//!   `ConnectionManager.qml`'s `Component.onCompleted` ever got a turn to
//!   read it. `DefinitionsModelState`-level testing alone cannot catch
//!   that regression, since the bug is specifically about *which caller*
//!   (bridge vs. QML) reads the bridge invokable first.
//! - `has_recovery_warning_on_an_unconfigured_definitions_model_is_false_not_a_panic`
//!   and `has_recovery_warning_peeks_the_real_adapters_without_draining`
//!   are a later, cross-feature regression fix's own fence (`main.qml`'s
//!   new `hasRecoveryWarning` startup peek, added to auto-open the
//!   Connections dialog when a corrupt-file recovery is pending): the
//!   safe-on-unconfigured and never-drains properties both need a real
//!   `DefinitionsModel` QObject to prove, for the same "which caller/which
//!   invokable" reason as the test above.
//!
//! ## Startup sequence
//!
//! `main()`'s full order, this module's part in **bold**:
//!
//! 1. `telemetry::init()` — the `tracing` subscriber and panic hook must be
//!    live before anything below logs (docs/standards/logging-errors.md).
//! 2. **[`assemble`]** — construct `Oo7SecretStore`, `TokioPostgresDbGateway`,
//!    `PgIntrospector` (`specs/reverse-engineering/tasks.md` task 21),
//!    `crate::layout_jobs::LayoutJobRunner` (`specs/diagram-layout/tasks.md`
//!    task 18 — see that module's own doc for why it owns a second,
//!    separate background runtime rather than sharing the gateway's or the
//!    introspector's own), `crate::project_service::ProjectService`
//!    (`specs/project-save-load/tasks.md` task 12 — a third dedicated
//!    `BackgroundRuntime` instance, for the same workload-isolation reason;
//!    see that module's own doc), and a fresh, empty, shared
//!    `Arc<Mutex<DefinitionsCollection>>`. The caller supplies the
//!    already-constructed `DefinitionStore` (production:
//!    `JsonDefinitionStore::xdg()`; tests: a tempdir-backed
//!    `JsonDefinitionStore::new(..)`) so this function's own success or
//!    failure is only ever about the adapters it actually builds.
//! 3. `QGuiApplication::new()` → `QQmlApplicationEngine::new()` (Qt's own
//!    application object first, matching docs/standards/CXX-QT.md's
//!    recipe literally), then `DefinitionsModel::new()`, `.configure(..)`,
//!    and `.load()` — seeds the collection from disk and records any
//!    corrupt-file recovery warning ([`Composition`]'s fields are exactly
//!    `configure`'s parameters) without ever reading it back, since the
//!    QML surface is the sole, first consumer (this module's own doc
//!    above); `ConnectionManagerBridge::new()` and `.configure(..)` share
//!    the same collection; `ImportWizardBridge::new()` and `.configure(..)`
//!    reuse `ConnectionManagerBridge::session_registry()`'s own
//!    `SessionRegistry` instance (`specs/reverse-engineering/tasks.md` task
//!    21).
//! 4. `set_initial_properties` (every configured QObject, via
//!    `qobject_variant::qobject_to_qvariant`) → `load()`, guarded by the
//!    `objectCreated` signal → `exec()`.

use std::sync::{Arc, Mutex};

use anyhow::Context;

use adapter_pg::{PgIntrospector, TokioPostgresDbGateway};
use adapter_secrets::Oo7SecretStore;
use pg_schema_core::connection::DefinitionsCollection;
use pg_schema_core::ports::{DbGateway, DefinitionStore, SecretStore};
use pg_schema_core::reverse_engineering::Introspector;

use crate::layout_jobs::LayoutJobRunner;
use crate::project_service::ProjectService;

/// Every port instance and the shared collection `main()` needs to
/// `configure` the `ui` QObjects — everything except the QObjects
/// themselves and the Qt application/engine (the module doc's numbered
/// sequence, step 2).
pub struct Composition {
    pub secrets: Arc<dyn SecretStore>,
    pub definitions_store: Arc<dyn DefinitionStore>,
    pub gateway: Arc<dyn DbGateway>,
    pub definitions: Arc<Mutex<DefinitionsCollection>>,
    /// The reverse-engineering import wizard's own port
    /// (`specs/reverse-engineering/tasks.md` task 21) — `adapter_pg::PgIntrospector`,
    /// behind `pg_schema_core::reverse_engineering::Introspector`, exactly
    /// mirroring how `gateway` above is built and typed. `crates/ui`
    /// depends only on the port trait (ADR-003/CXX-QT.md: bridge code
    /// never links an adapter crate directly), so this is the one place
    /// the concrete `adapter-pg` type is named.
    pub introspector: Arc<dyn Introspector>,
    /// `specs/diagram-layout/tasks.md` task 18's own composition-root
    /// plumbing (`crate::layout_jobs`'s own module doc has the full
    /// design rationale) — built once here, following the exact same
    /// pattern as `gateway`/`introspector` above. Not a port trait object
    /// (unlike `gateway`/`introspector` above): this is app-internal
    /// plumbing over an already-concrete, always-real dependency, not a
    /// boundary crossing `pg_schema_core::ports` exists to abstract.
    ///
    /// Task 19's own `ui::diagram_layout_controller::qobject::DiagramLayoutController::configure`
    /// cannot take this field's own concrete type directly, though — `ui`
    /// cannot depend on `crates/app` (`crates/app` already depends on `ui`;
    /// the reverse would be a Cargo cycle). `ui::diagram_canvas_state::LayoutJobSubmitter`
    /// is the closure-shaped seam that resolves it: `Arc::clone(&self.layout_jobs)`,
    /// wrapped as `Arc::new(move |compute, on_complete| layout_jobs.submit(compute, on_complete))`,
    /// is exactly what a future composition-root caller (task 22/23, once a
    /// real `DiagramLayoutController` is constructed and registered) hands
    /// to `configure` — proven genuine, with this real field, by this
    /// module's own `layout_job_runner_delivers_a_real_diagram_layout_outcome_through_submit_layout_job`
    /// test. See `ui::diagram_canvas_state`'s own module doc, "Wiring
    /// `LayoutJobRunner` in", for the full crate-boundary rationale.
    pub layout_jobs: Arc<LayoutJobRunner>,
    /// `specs/project-save-load/tasks.md` task 12's own composition-root
    /// plumbing (`crate::project_service`'s own module doc has the full
    /// design rationale) — built once here, following the exact same
    /// pattern as `layout_jobs` above. Not a port trait object: this is
    /// app-internal orchestration over already-concrete `core` writer
    /// and `adapter-fs` I/O, not a boundary crossing
    /// `pg_schema_core::ports` exists to abstract. No QML bridge is
    /// wired from this field in this task (task 14).
    pub project: Arc<ProjectService>,
}

/// Builds every adapter and the shared, still-empty collection.
/// `definitions_store` is injected rather than resolved here (production
/// resolves it from the real XDG directory; tests point it at a tempdir) —
/// see the module doc's numbered sequence for why this function's own job
/// stops at the secrets/gateway/introspector adapters and the fresh
/// collection.
pub fn assemble(definitions_store: Arc<dyn DefinitionStore>) -> anyhow::Result<Composition> {
    let secrets: Arc<dyn SecretStore> =
        Arc::new(Oo7SecretStore::new().context("failed to initialize the secret-store adapter")?);
    let gateway: Arc<dyn DbGateway> = Arc::new(
        TokioPostgresDbGateway::new()
            .context("failed to start the database gateway's background runtime")?,
    );
    let introspector: Arc<dyn Introspector> = Arc::new(
        PgIntrospector::new().context("failed to start the introspector's background runtime")?,
    );
    let layout_jobs = Arc::new(
        LayoutJobRunner::new()
            .context("failed to start the layout-job runner's background runtime")?,
    );
    let project = Arc::new(
        ProjectService::new()
            .context("failed to start the project save/load service's background runtime")?,
    );
    let definitions = Arc::new(Mutex::new(DefinitionsCollection::new()));

    Ok(Composition {
        secrets,
        definitions_store,
        gateway,
        definitions,
        introspector,
        layout_jobs,
        project,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use adapter_config::JsonDefinitionStore;
    use pg_schema_core::ports::DefinitionStore;

    #[test]
    fn assemble_constructs_every_adapter_and_an_empty_shared_collection() {
        let tmp = tempfile::tempdir().unwrap();
        let store: Arc<dyn DefinitionStore> = Arc::new(JsonDefinitionStore::new(tmp.path()));

        let composition =
            super::assemble(store).expect("assemble must succeed with hermetic adapters");

        assert!(
            composition.definitions.lock().unwrap().list().is_empty(),
            "assemble seeds an empty collection — DefinitionsModel::load populates it later"
        );
    }

    /// `specs/diagram-layout/tasks.md` task 18's own wiring proof: the
    /// `layout_jobs` runner `assemble` builds is not merely present but
    /// genuinely usable through the real composition root — submitting a
    /// job through `composition.layout_jobs` and receiving its result back
    /// via callback, exactly the same object a future `ui`-layer bridge
    /// (task 19+) would receive from `Arc::clone(&composition.layout_jobs)`.
    #[test]
    fn assembled_layout_jobs_runner_submits_and_delivers_a_real_result() {
        let tmp = tempfile::tempdir().unwrap();
        let store: Arc<dyn DefinitionStore> = Arc::new(JsonDefinitionStore::new(tmp.path()));
        let composition = super::assemble(store).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();

        let _handle = composition.layout_jobs.submit(
            || 40 + 2,
            Box::new(move |value| {
                let _ = tx.send(value);
            }),
        );

        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap(),
            42,
            "the composition root's own layout_jobs field must be a working runner"
        );
    }

    /// `specs/project-save-load/tasks.md` task 12's own wiring proof: the
    /// `project` service `assemble` builds is not merely present but
    /// genuinely usable through the real composition root — a save-as
    /// of a tiny in-memory model and a load back through the same
    /// service instance, exactly the object a future `ui`-layer bridge
    /// (task 14) would receive from `Arc::clone(&composition.project)`.
    #[test]
    fn assembled_project_service_saves_and_loads_a_small_project() {
        use crate::project_service::WorkingProject;
        use pg_schema_core::layout::LayoutSnapshot;
        use pg_schema_core::model::{EntityId, ObjectName, SchemaModel};
        use pg_schema_core::workspace_state::WorkspaceState;

        let tmp = tempfile::tempdir().unwrap();
        let store: Arc<dyn DefinitionStore> = Arc::new(JsonDefinitionStore::new(tmp.path()));
        let composition = super::assemble(store).unwrap();

        let schema = SchemaModel::new(
            EntityId::new("sch_hr").unwrap(),
            ObjectName::new("hr").unwrap(),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        );
        composition.project.set_working(WorkingProject::new(
            vec![schema],
            vec![],
            LayoutSnapshot::new(),
        ));

        let project_dir = tempfile::tempdir().unwrap();
        let ws = WorkspaceState::new();
        let (save_tx, save_rx) = std::sync::mpsc::channel();
        let _save = composition.project.save_as(
            project_dir.path().to_path_buf(),
            false,
            ws.clone(),
            Box::new(move |result| {
                let _ = save_tx.send(result);
            }),
        );
        save_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap()
            .expect("the composition root's own project field must save");

        let loader = super::assemble(Arc::new(JsonDefinitionStore::new(tmp.path()))).unwrap();
        let (load_tx, load_rx) = std::sync::mpsc::channel();
        let _load = loader.project.load(
            project_dir.path().to_path_buf(),
            ws,
            Box::new(move |result| {
                let _ = load_tx.send(result);
            }),
        );
        let loaded = load_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap()
            .expect("the composition root's own project field must load");
        assert_eq!(
            loaded.schemas()[0].name().as_str(),
            "hr",
            "the composition root's own project field must deliver a real LoadedProject -- not a stub"
        );
    }

    /// `specs/diagram-layout/tasks.md` task 19's own wiring proof — the
    /// counterpart of `assembled_layout_jobs_runner_submits_and_delivers_a_real_result`
    /// just above, this time through `ui`'s own new
    /// `diagram_canvas_state::submit_layout_job`, the entry point
    /// `ui::diagram_layout_controller::qobject::DiagramLayoutController::load_graph`
    /// itself calls. `ui::diagram_canvas_state`'s own module doc ("Wiring
    /// `LayoutJobRunner` in") explains why the real
    /// `crate::layout_jobs::LayoutJobRunner` cannot be named from `ui`
    /// crate code directly (a Cargo cycle: `crates/app` already depends on
    /// `ui`) — `LayoutJobSubmitter` is the closure-shaped seam that
    /// resolves it, and this test is the one place both the real
    /// `LayoutJobRunner` and `ui`'s new types are simultaneously nameable,
    /// so it is where that seam's own genuineness gets proven: the real
    /// runner, wrapped in exactly the closure shape
    /// `DiagramLayoutController::configure` expects, submits a real
    /// `LayoutGraph` and delivers a real, off-thread-computed
    /// `DiagramLayoutOutcome` — not a stub — matching what a direct,
    /// synchronous `ui::diagram_canvas_state::compute_layout` call over the
    /// identical graph produces.
    #[test]
    fn layout_job_runner_delivers_a_real_diagram_layout_outcome_through_submit_layout_job() {
        use pg_schema_core::layout::{LayoutGraph, LayoutNode, NodeKind};
        use pg_schema_core::model::EntityId;
        use ui::diagram_canvas_state::{LayoutJobSubmitter, compute_layout, submit_layout_job};

        fn id(value: &str) -> EntityId {
            EntityId::new(value).unwrap()
        }

        let tmp = tempfile::tempdir().unwrap();
        let store: Arc<dyn DefinitionStore> = Arc::new(JsonDefinitionStore::new(tmp.path()));
        let composition = super::assemble(store).unwrap();

        let mut graph = LayoutGraph::new();
        graph
            .add_node(LayoutNode::new(
                id("tbl_orders"),
                "sales.orders",
                NodeKind::Table,
            ))
            .unwrap();
        graph
            .add_node(LayoutNode::new(
                id("tbl_customers"),
                "sales.customers",
                NodeKind::Table,
            ))
            .unwrap();
        graph
            .add_edge(id("tbl_orders"), id("tbl_customers"))
            .unwrap();
        let expected = compute_layout(&graph);

        // Exactly the closure shape `DiagramLayoutController::configure`
        // expects (`ui::diagram_canvas_state::LayoutJobSubmitter`), wrapping
        // the real, already-assembled `LayoutJobRunner` — a future
        // composition-root wiring (task 22/23) builds this same closure to
        // hand into a real `DiagramLayoutController` instance.
        let layout_jobs = Arc::clone(&composition.layout_jobs);
        let submitter: LayoutJobSubmitter =
            Arc::new(move |compute, on_complete| layout_jobs.submit(compute, on_complete));

        let (tx, rx) = std::sync::mpsc::channel();
        let _handle = submit_layout_job(
            &submitter,
            graph,
            Box::new(move |outcome| {
                let _ = tx.send(outcome);
            }),
        );

        let delivered = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert_eq!(
            delivered, expected,
            "the real LayoutJobRunner must deliver the real, correct DiagramLayoutOutcome -- \
             not a stub"
        );
    }

    /// `specs/diagram-layout/tasks.md` task 20's own wiring proof — the
    /// drag-reroute counterpart of
    /// `layout_job_runner_delivers_a_real_diagram_layout_outcome_through_submit_layout_job`
    /// just above, this time through `ui`'s own new
    /// `diagram_canvas_state::submit_drag_reroute_job`, the entry point
    /// `ui::diagram_layout_controller::qobject::DiagramLayoutController::drag_table`/
    /// `commit_table_drag` themselves call. Same closure-shaped
    /// `LayoutJobSubmitter` seam, same real, already-assembled
    /// `LayoutJobRunner`: submits a real drag re-route (one node's live
    /// position, over a baseline built by a real `compute_layout_with_arrangement`
    /// call) and delivers a real, off-thread-computed `DiagramLayoutOutcome`
    /// — not a stub — matching a direct, synchronous
    /// `ui::diagram_canvas_state::compute_drag_reroute` call over the
    /// identical inputs.
    #[test]
    fn layout_job_runner_delivers_a_real_drag_reroute_outcome_through_submit_drag_reroute_job() {
        use pg_schema_core::layout::{LayoutGraph, LayoutNode, NodeKind, Position};
        use pg_schema_core::model::EntityId;
        use ui::diagram_canvas_state::{
            LayoutJobSubmitter, compute_drag_reroute, compute_layout_with_arrangement,
            submit_drag_reroute_job,
        };

        fn id(value: &str) -> EntityId {
            EntityId::new(value).unwrap()
        }

        let tmp = tempfile::tempdir().unwrap();
        let store: Arc<dyn DefinitionStore> = Arc::new(JsonDefinitionStore::new(tmp.path()));
        let composition = super::assemble(store).unwrap();

        let mut graph = LayoutGraph::new();
        graph
            .add_node(LayoutNode::new(
                id("tbl_orders"),
                "sales.orders",
                NodeKind::Table,
            ))
            .unwrap();
        graph
            .add_node(LayoutNode::new(
                id("tbl_customers"),
                "sales.customers",
                NodeKind::Table,
            ))
            .unwrap();
        graph
            .add_edge(id("tbl_orders"), id("tbl_customers"))
            .unwrap();
        let (_, arrangement) = compute_layout_with_arrangement(&graph);
        let dragged = id("tbl_orders");
        let new_position = Position::new(640.0, 320.0);
        let expected = compute_drag_reroute(&graph, &arrangement, &dragged, new_position);

        let layout_jobs = Arc::clone(&composition.layout_jobs);
        let submitter: LayoutJobSubmitter =
            Arc::new(move |compute, on_complete| layout_jobs.submit(compute, on_complete));

        let (tx, rx) = std::sync::mpsc::channel();
        let _handle = submit_drag_reroute_job(
            &submitter,
            graph,
            arrangement,
            dragged,
            new_position,
            Box::new(move |outcome| {
                let _ = tx.send(outcome);
            }),
        );

        let delivered = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert_eq!(
            delivered, expected,
            "the real LayoutJobRunner must deliver the real, correct drag-reroute \
             DiagramLayoutOutcome -- not a stub"
        );
    }

    /// Proves the full non-GUI startup sequence end to end: the adapters
    /// `assemble` builds, handed to the same pure `DefinitionsModelState`
    /// `DefinitionsModel::configure` builds internally
    /// (`ui::view_model::DefinitionsModelState`), correctly load a
    /// deliberately corrupt `connections.json` and surface the recovery
    /// warning docs/reference/app-config.md's corrupt-file rule requires —
    /// everything task 20 wires except the QObject/QML layer itself (see
    /// the module doc's precedent for why real `#[qobject]` construction
    /// stays out of this crate's own unit tier too).
    #[test]
    fn assembled_adapters_load_a_corrupt_file_and_surface_the_recovery_warning() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("connections.json"), b"not valid json").unwrap();
        let store: Arc<dyn DefinitionStore> = Arc::new(JsonDefinitionStore::new(tmp.path()));

        let composition = super::assemble(Arc::clone(&store)).unwrap();
        let mut state = ui::view_model::DefinitionsModelState::new(
            Arc::clone(&composition.secrets),
            Arc::clone(&composition.definitions_store),
            Arc::clone(&composition.definitions),
        );

        state
            .load()
            .expect("a corrupt file recovers rather than failing load");

        assert!(
            composition.definitions.lock().unwrap().list().is_empty(),
            "a corrupt file starts the app with an empty list (spec.md)"
        );
        assert!(
            state.take_recovery_warning().is_some(),
            "a corrupt file's recovery must surface a warning (spec.md)"
        );
    }

    /// Regression fence for the recovery-warning drain bug the cascade
    /// review caught (task 20): `main()` used to call
    /// `DefinitionsModel::takeRecoveryWarning()` itself, right after
    /// `load()` — which silently emptied the one-shot warning before
    /// `ConnectionManager.qml`'s `Component.onCompleted` (the QML surface
    /// this task added specifically to show it) ever got a turn. The fix
    /// is that `main()` never calls `take_recovery_warning()` at all; this
    /// test proves the *first* caller after `configure`/`load` — standing
    /// in for that `Component.onCompleted` read — still gets the message,
    /// and that the one-shot contract holds on a second read. Deliberately
    /// constructs the real `ui::definitions_model::qobject::DefinitionsModel`
    /// QObject (not just `DefinitionsModelState`, unlike the test above):
    /// the bug was specifically about *which caller* reads the bridge
    /// invokable first, which a state-level test cannot distinguish — see
    /// the module doc's own note on this one exception to the "no real
    /// QObject in this crate's tests" precedent.
    #[test]
    fn definitions_model_surfaces_the_recovery_warning_to_its_first_caller_only() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("connections.json"), b"not valid json").unwrap();
        let store: Arc<dyn DefinitionStore> = Arc::new(JsonDefinitionStore::new(tmp.path()));

        let composition = super::assemble(store).unwrap();

        let mut definitions_model = ui::definitions_model::qobject::DefinitionsModel::new();
        definitions_model.pin_mut().configure(
            composition.secrets,
            composition.definitions_store,
            composition.definitions,
        );
        definitions_model.pin_mut().load();

        // `main()` must NOT call `take_recovery_warning()` here — that was
        // the bug. The next read below is the first one, exactly as
        // `ConnectionManager.qml`'s `Component.onCompleted` is in the real
        // composition root.

        let first_read = definitions_model.pin_mut().take_recovery_warning();
        assert!(
            !first_read.is_empty(),
            "the QML-facing first caller must still see the recovery warning"
        );

        let second_read = definitions_model.pin_mut().take_recovery_warning();
        assert!(
            second_read.is_empty(),
            "take_recovery_warning is one-shot: a second read must be empty"
        );
    }

    /// `hasRecoveryWarning` is `main.qml`'s own new startup-time peek (the
    /// cross-feature fix for the regression `specs/reverse-engineering/
    /// tasks.md` task 20 introduced: re-hosting `ConnectionManager.qml`
    /// behind a lazily-instantiated Connections dialog meant its
    /// `Component.onCompleted`/`takeRecoveryWarning` read only ran if the
    /// user happened to open the dialog). This proves it is safe to call
    /// on a real `DefinitionsModel` QObject that was never `configure`d at
    /// all — `crates/ui/tests/workspace_shell_qml.rs`'s own wrapper
    /// document calls `main.qml`'s `Component.onCompleted` unconditionally
    /// against exactly such an unconfigured instance, and must not panic.
    #[test]
    fn has_recovery_warning_on_an_unconfigured_definitions_model_is_false_not_a_panic() {
        let definitions_model = ui::definitions_model::qobject::DefinitionsModel::new();

        assert!(
            !definitions_model.has_recovery_warning(),
            "an unconfigured model has nothing pending, and must not panic"
        );
    }

    /// `hasRecoveryWarning` must never drain the warning `takeRecoveryWarning`
    /// drains: peeking is how `main.qml`'s own top level decides whether to
    /// auto-open the Connections dialog, and `ConnectionManager.qml`'s own
    /// `Component.onCompleted` must still find the warning there to
    /// actually display it once that dialog opens. Proves the property
    /// holds end to end, through the real adapters `assemble` builds (not
    /// just `DefinitionsModelState` — this module's own doc explains why a
    /// real QObject is this file's one exception to `ui`'s "no real
    /// QObject in a `#[test]`" precedent).
    #[test]
    fn has_recovery_warning_peeks_the_real_adapters_without_draining() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("connections.json"), b"not valid json").unwrap();
        let store: Arc<dyn DefinitionStore> = Arc::new(JsonDefinitionStore::new(tmp.path()));

        let composition = super::assemble(store).unwrap();

        let mut definitions_model = ui::definitions_model::qobject::DefinitionsModel::new();
        definitions_model.pin_mut().configure(
            composition.secrets,
            composition.definitions_store,
            composition.definitions,
        );
        definitions_model.pin_mut().load();

        assert!(definitions_model.has_recovery_warning());
        assert!(
            definitions_model.has_recovery_warning(),
            "peeking must be repeatable -- it must never drain the warning"
        );

        let taken = definitions_model.pin_mut().take_recovery_warning();
        assert!(
            !taken.is_empty(),
            "the real, one-shot reader must still see the warning after any number of peeks"
        );
        assert!(
            !definitions_model.has_recovery_warning(),
            "once take_recovery_warning drains it, the peek must reflect that too"
        );
    }
}
