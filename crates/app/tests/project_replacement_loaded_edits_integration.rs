//! Project replacement over a project that holds real edits.
//!
//! Every test in `crates/ui/tests/project_save_load_qml.rs` reaches the dirty
//! state through `ProjectBridge::notify_imported`, which forces `dirty` and
//! bypasses the observer-driven `refresh_dirty` the shipped application
//! relies on. None of them proves that a real load followed by a real,
//! confirmed edit makes the replacement prompt appear. This binary does.
//!
//! The composition is the production one: the shipped `ProjectController.qml`
//! hosted over `ProjectServicePort(ProjectService)` with
//! `wire_confirmed_workspace`, a real `EditSessionBridge`, a real
//! `WorkspaceModel` and a real `LayoutJobRunner`. No `InMemoryProject`, and
//! no `notify_imported` anywhere: a case starts from two projects saved on
//! disk, loads the first through `ProjectBridge::load`, reaches the dirty
//! state only through confirmed edits (a schema rename, a table creation, a
//! table drag), optionally undoes some of them, and then asks for a
//! replacement through the controller, the way `main.qml` does.
//!
//! Like every sibling integration file, this binary owns one Qt application
//! and one `#[test]`.
//!
//! ## The driven range and its oracle
//!
//! The test enumerates (no randomness, so every run is identical) the
//! product of
//!
//! - the edit kind: rename schema, create table, drag a table, and the three
//!   interleaved (edits cycle through those three kinds);
//! - the number of confirmed edits, 0 to 3;
//! - the number of undos, 0 to the number of edits;
//! - the request: `openAction.trigger()` (the Project > Open menu entry) or
//!   `openRecent(dirB, false)` (a recent-projects entry);
//! - when the project holds unsaved work, the decision: cancel, discard,
//!   save (which succeeds), and save (which fails on a read-only project
//!   directory).
//!
//! The independent oracle is a test-side stack of expected project shapes (the
//! schema name, the table names, and the position of the dragged table), with
//! a cursor that edits push to and undos pop from. It knows nothing of
//! `ConfirmedWorkspace`, `DirtyState` or `ProjectController`. From it the test
//! derives, for every case:
//!
//! - a prompt appears if and only if `edits - undos > 0`;
//! - cancel keeps the pre-request confirmed snapshot, the dirty state, the
//!   undo and redo availability, and writes nothing;
//! - discard loads the other project, clean, with undo and redo unavailable,
//!   and writes nothing;
//! - a successful save writes the shape the stack held at the request (read
//!   back from disk with `adapter_fs::load_project`), then loads the other
//!   project, clean, with undo and redo unavailable;
//! - a failed save loads nothing and the project stays dirty with its undo
//!   history;
//! - the controller holds no pending close and no pending open path at the
//!   end of any case.
//!
//! The read-only-directory legs skip under root, exactly as
//! `crates/adapter-fs/src/save.rs`'s own permission test does.
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app::layout_jobs::LayoutJobRunner;
use app::project_service::ProjectService;
use app::project_wiring::{ProjectServicePort, wire_confirmed_workspace};
use cxx_qt::Threading;
use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString,
    QUrl,
};
use pg_schema_core::layout::{LayoutSnapshot, NodePosition, Position};
use pg_schema_core::model::{EntityId, ObjectName, RowSecurity, SchemaModel, Table};
use pg_schema_core::project::{ProjectWriteInput, write_project};
use pg_schema_core::workspace_state::WorkspaceState;
use ui::confirmed_workspace::ConfirmedWorkspace;
use ui::edit_session_bridge::qobject::EditSessionBridge;
use ui::i18n::bridge_state::LanguageOverridePersister;
use ui::i18n::catalog::{CatalogRegistry, shipped_catalogs};
use ui::i18n::resolver::Resolver;
use ui::i18n::selector::LanguageOverride;
use ui::i18n_bridge::qobject::TranslationBridge;
use ui::project_bridge::qobject::ProjectBridge;
use ui::project_ops::InMemoryProject;
use ui::qml_smoke_probe::qobject::QmlSmokeProbe;
use ui::undo_bridge::qobject::UndoHistoryBridge;
use ui::workspace_model::qobject::WorkspaceModel;

/// The scenario count the pre-existing tests drive (one per request and
/// decision, all reached through `notify_imported`).
const BASELINE_SCENARIOS: usize = 10;
/// The enumerated matrix, deduplicated, with the save-fail legs counted.
const MATRIX_CASES: usize = 218;
const WAIT_BOUND: Duration = Duration::from_secs(8);

const DRAGGED_TABLE: &str = "t_a";

#[derive(Clone, Copy, Debug, PartialEq)]
enum EditKind {
    Rename,
    CreateTable,
    Drag,
    Mixed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Request {
    OpenMenu,
    Recent,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Decision {
    /// No prompt is expected, so no decision is taken.
    None,
    Cancel,
    Discard,
    SaveOk,
    SaveFail,
}

#[derive(Clone, Copy, Debug)]
struct Case {
    kind: EditKind,
    edits: usize,
    undos: usize,
    request: Request,
    decision: Decision,
}

impl Case {
    fn label(&self) -> String {
        format!(
            "{:?} edits={} undos={} {:?} {:?}",
            self.kind, self.edits, self.undos, self.request, self.decision
        )
    }
}

fn enumerate_cases() -> Vec<Case> {
    let mut cases = Vec::new();
    for kind in [
        EditKind::Rename,
        EditKind::CreateTable,
        EditKind::Drag,
        EditKind::Mixed,
    ] {
        for edits in 0..=3 {
            if edits == 0 && kind != EditKind::Rename {
                continue;
            }
            for undos in 0..=edits {
                for request in [Request::OpenMenu, Request::Recent] {
                    let decisions: &[Decision] = if edits > undos {
                        &[
                            Decision::Cancel,
                            Decision::Discard,
                            Decision::SaveOk,
                            Decision::SaveFail,
                        ]
                    } else {
                        &[Decision::None]
                    };
                    for &decision in decisions {
                        cases.push(Case {
                            kind,
                            edits,
                            undos,
                            request,
                            decision,
                        });
                    }
                }
            }
        }
    }
    cases
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Edit {
    Rename,
    CreateTable,
    Drag,
}

fn edit_for(kind: EditKind, index: usize) -> Edit {
    match kind {
        EditKind::Rename => Edit::Rename,
        EditKind::CreateTable => Edit::CreateTable,
        EditKind::Drag => Edit::Drag,
        EditKind::Mixed => [Edit::Rename, Edit::CreateTable, Edit::Drag][index % 3],
    }
}

/// The oracle's (and the observed state's) view of a project: everything the
/// edits change and nothing the layout engine decides.
#[derive(Clone, Debug, PartialEq)]
struct Shape {
    schema: String,
    tables: Vec<String>,
    dragged_at: Option<(f64, f64)>,
}

fn shape_of(schemas: &[SchemaModel], layout: &LayoutSnapshot) -> Shape {
    let schema = &schemas[0];
    let mut tables: Vec<String> = schema
        .tables()
        .iter()
        .map(|table| table.name().as_str().to_string())
        .collect();
    tables.sort();
    let dragged_at = layout
        .position_of(&EntityId::new(DRAGGED_TABLE).unwrap())
        .map(|node| (node.position().x, node.position().y));
    Shape {
        schema: schema.name().as_str().to_string(),
        tables,
        dragged_at,
    }
}

fn table(id: &str, name: &str) -> Table {
    Table::new(
        EntityId::new(id).unwrap(),
        ObjectName::new(name).unwrap(),
        None,
        false,
        vec![],
        vec![],
        vec![],
        vec![],
        RowSecurity::new(false, false),
        vec![],
        None,
        None,
    )
}

fn schema(id: &str, name: &str, tables: Vec<Table>) -> SchemaModel {
    SchemaModel::new(
        EntityId::new(id).unwrap(),
        ObjectName::new(name).unwrap(),
        None,
        vec![],
        vec![],
        vec![],
        vec![],
        tables,
        vec![],
        vec![],
        vec![],
        vec![],
    )
}

fn place(layout: &mut LayoutSnapshot, id: &str, x: f64, y: f64) {
    layout.set_position(NodePosition::new(
        EntityId::new(id).unwrap(),
        Position::new(x, y),
        false,
    ));
}

/// Project A: the one every case loads and edits.
fn project_a() -> (Vec<SchemaModel>, LayoutSnapshot) {
    let mut layout = LayoutSnapshot::new();
    place(&mut layout, DRAGGED_TABLE, 50.0, 60.0);
    place(&mut layout, "t_b", 250.0, 60.0);
    (
        vec![schema(
            "sch_a",
            "alpha",
            vec![table(DRAGGED_TABLE, "a"), table("t_b", "b")],
        )],
        layout,
    )
}

/// Project B: the replacement.
fn project_b() -> (Vec<SchemaModel>, LayoutSnapshot) {
    let mut layout = LayoutSnapshot::new();
    place(&mut layout, "t_x", 10.0, 10.0);
    (
        vec![schema("sch_b", "beta", vec![table("t_x", "x")])],
        layout,
    )
}

fn pristine_a() -> Shape {
    let (schemas, layout) = project_a();
    shape_of(&schemas, &layout)
}

fn pristine_b() -> Shape {
    let (schemas, layout) = project_b();
    shape_of(&schemas, &layout)
}

fn write_fixture(directory: &Path, project: (Vec<SchemaModel>, LayoutSnapshot)) {
    let (schemas, layout) = project;
    let files = write_project(&ProjectWriteInput::new(&schemas, &[], &layout)).unwrap();
    adapter_fs::save_project(directory, &files).unwrap();
}

fn disk_shape(directory: &Path) -> Shape {
    let loaded = adapter_fs::load_project(directory).unwrap();
    shape_of(loaded.schemas(), loaded.layout())
}

/// Mirrors `crates/adapter-fs/src/save.rs`'s own helper: root bypasses Unix
/// permission checks, which would defeat the read-only-directory leg.
fn running_as_root() -> bool {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find(|line| line.starts_with("Uid:"))
                .map(|line| line.split_whitespace().nth(1) == Some("0"))
        })
        .unwrap_or(false)
}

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

struct Harness {
    app: cxx::UniquePtr<QGuiApplication>,
    _timer: cxx::UniquePtr<QQmlApplicationEngine>,
}

impl Harness {
    fn new() -> Self {
        unsafe {
            std::env::set_var("QT_QPA_PLATFORM", "offscreen");
        }
        let app = QGuiApplication::new();
        let mut timer = QQmlApplicationEngine::new();
        timer.pin_mut().load_data(
            &QByteArray::from(
                "import QtQuick\nTimer { interval: 1; running: true; repeat: true; onTriggered: Qt.quit() }",
            ),
            &QUrl::from("file:///project_replacement_timer.qml"),
        );
        Self { app, _timer: timer }
    }

    fn settle(&mut self, rounds: usize) {
        for _ in 0..rounds {
            self.app.pin_mut().exec();
        }
    }

    fn pump_until(&mut self, what: &str, predicate: impl Fn() -> bool) {
        let start = Instant::now();
        while !predicate() {
            assert!(start.elapsed() < WAIT_BOUND, "timed out waiting for {what}");
            self.app.pin_mut().exec();
        }
    }
}

/// The hosted controller document. The handlers mirror `main.qml`: the
/// replacement prompt is counted, the folder picker's `onAccepted` is
/// simulated by loading the other project (`main.qml:507-509`), and an error
/// dialog is counted. Everything the test reads back goes through the probe.
const HOST_QML: &str = r#"
import QtQuick
import PgSchema.ConnectionManagement 1.0

Item {
    id: host

    required property TranslationBridge translationBridge
    required property ProjectBridge projectBridge
    required property WorkspaceModel workspaceModel
    required property QmlSmokeProbe probe

    property int prompts: 0
    property int pickers: 0
    property int errors: 0
    property int loads: 0

    function report() {
        probe.record("prompts", prompts.toString());
        probe.record("pickers", pickers.toString());
        probe.record("errors", errors.toString());
        probe.record("loads", loads.toString());
        probe.record("pending-close", controller.pendingClose);
        probe.record("pending-open", controller.pendingOpenPath);
    }

    ProjectController {
        id: controller

        bridge: host.projectBridge
        translationBridge: host.translationBridge
        workspaceModel: host.workspaceModel
        onClosePromptRequested: {
            host.prompts++;
            host.report();
        }
        onOpenFolderRequested: {
            host.pickers++;
            host.projectBridge.load(controller.folderPath(__PICKED__));
            host.report();
        }
        onErrorRequested: (messageKey, detail) => {
            host.errors++;
            host.report();
        }
        onPendingCloseChanged: host.report()
        onPendingOpenPathChanged: host.report()
    }

    Connections {
        target: host.projectBridge

        function onLoadSucceeded() {
            host.loads++;
            host.report();
        }
    }

    Component.onCompleted: {
        __REQUEST__;
        probe.record("prompts-after-request", host.prompts.toString());
        probe.record("pickers-after-request", host.pickers.toString());
        __DECISION__;
        host.report();
    }
}
"#;

/// One production composition, rebuilt per case.
struct World {
    service: Arc<ProjectService>,
    workspace: cxx::UniquePtr<WorkspaceModel>,
    editor: cxx::UniquePtr<EditSessionBridge>,
    project: cxx::UniquePtr<ProjectBridge>,
    undo: cxx::UniquePtr<UndoHistoryBridge>,
    state: ConfirmedWorkspace,
    translation: cxx::UniquePtr<TranslationBridge>,
    probe: cxx::UniquePtr<QmlSmokeProbe>,
    dir_a: tempfile::TempDir,
    dir_b: tempfile::TempDir,
    // Test-side counters: how many undo and redo steps the user can take.
    undo_depth: usize,
    redo_depth: usize,
    next_edit: usize,
}

impl World {
    /// Saves projects A and B on disk, then loads A through
    /// `ProjectBridge::load`. The project is clean afterwards, and nothing
    /// has called `notify_imported`.
    fn load_a(harness: &mut Harness) -> Self {
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        write_fixture(dir_a.path(), project_a());
        write_fixture(dir_b.path(), project_b());

        let service = Arc::new(ProjectService::new().unwrap());
        let mut workspace = WorkspaceModel::new();
        let jobs = Arc::new(LayoutJobRunner::new().unwrap());
        workspace
            .pin_mut()
            .configure_diagram_layout(Arc::new(move |compute, done| jobs.submit(compute, done)));
        let mut editor = EditSessionBridge::new();
        let mut project = ProjectBridge::new();
        project.pin_mut().configure(
            Arc::new(ProjectServicePort::new(service.clone())),
            InMemoryProject::new().recents_port(),
            Arc::new(Mutex::new(WorkspaceState::new())),
            workspace.pin_mut().qt_thread(),
        );
        let mut undo = UndoHistoryBridge::new();
        let state = wire_confirmed_workspace(
            &service,
            editor.pin_mut(),
            workspace.pin_mut(),
            project.pin_mut(),
            undo.pin_mut(),
        );
        let mut world = Self {
            service,
            workspace,
            editor,
            project,
            undo,
            state,
            translation: configured_translation_bridge(),
            probe: QmlSmokeProbe::new(),
            dir_a,
            dir_b,
            undo_depth: 0,
            redo_depth: 0,
            next_edit: 0,
        };
        let target = QString::from(world.dir_a.path().to_str().unwrap());
        world.project.pin_mut().load(&target);
        let project = &world.project;
        harness.pump_until("the initial load", || !*project.busy());
        harness.settle(3);
        assert!(*world.project.has_project(), "A must be loaded");
        assert!(!*world.project.dirty(), "a freshly loaded project is clean");
        assert_eq!(
            world.service.directory().as_deref(),
            Some(world.dir_a.path())
        );
        world
    }

    /// Loads `name` into the editor, waiting for the load's queued rebind to
    /// land first.
    fn open_schema_draft(&mut self, harness: &mut Harness, name: &str) {
        let start = Instant::now();
        while !self.editor.pin_mut().load_schema(&QString::from(name)) {
            assert!(
                start.elapsed() < WAIT_BOUND,
                "the editor never bound the schema {name}"
            );
            harness.settle(1);
        }
    }

    fn open_table_draft(&mut self, harness: &mut Harness, schema_name: &str) {
        let start = Instant::now();
        while !self
            .editor
            .pin_mut()
            .load_create_table(&QString::from(schema_name))
        {
            assert!(
                start.elapsed() < WAIT_BOUND,
                "the editor never bound the schema {schema_name}"
            );
            harness.settle(1);
        }
    }

    /// Applies the next confirmed edit and returns the shape the oracle
    /// expects afterwards.
    fn edit(&mut self, harness: &mut Harness, edit: Edit, before: &Shape) -> Shape {
        self.next_edit += 1;
        let n = self.next_edit;
        let mut after = before.clone();
        match edit {
            Edit::Rename => {
                self.open_schema_draft(harness, &before.schema);
                let name = format!("renamed{n}");
                self.editor.pin_mut().set_name(QString::from(name.as_str()));
                assert!(self.editor.pin_mut().confirm(), "the rename must confirm");
                after.schema = name;
            }
            Edit::CreateTable => {
                self.open_table_draft(harness, &before.schema);
                let name = format!("made{n}");
                self.editor.pin_mut().set_name(QString::from(name.as_str()));
                assert!(
                    self.editor.pin_mut().confirm(),
                    "the table creation must confirm"
                );
                after.tables.push(name);
                after.tables.sort();
            }
            Edit::Drag => {
                let (x, y) = (100.0 + 10.0 * n as f64, 200.0 + 10.0 * n as f64);
                let id = QString::from(DRAGGED_TABLE);
                let start = Instant::now();
                loop {
                    if let Some(mut controller) =
                        self.workspace.pin_mut().diagram_layout_controller_mut(0)
                    {
                        controller.as_mut().commit_table_drag(&id, x, y);
                    }
                    let moved = self.state.current().and_then(|snapshot| {
                        snapshot
                            .layout
                            .position_of(&EntityId::new(DRAGGED_TABLE).unwrap())
                            .map(|node| (node.position().x, node.position().y))
                    }) == Some((x, y));
                    if moved {
                        break;
                    }
                    assert!(
                        start.elapsed() < WAIT_BOUND,
                        "the drag of {DRAGGED_TABLE} never reached the confirmed workspace"
                    );
                    harness.settle(1);
                }
                after.dragged_at = Some((x, y));
            }
        }
        self.undo_depth += 1;
        self.redo_depth = 0;
        after
    }

    fn undo_once(&mut self) {
        assert!(self.editor.pin_mut().undo(), "the undo must be available");
        self.undo_depth -= 1;
        self.redo_depth += 1;
    }

    fn observed_shape(&self) -> Shape {
        let snapshot = self.state.current().expect("a project is open");
        shape_of(&snapshot.schemas, &snapshot.layout)
    }

    /// Waits until every observer-driven surface agrees with the oracle's
    /// counters and the confirmed workspace holds the oracle's shape, then
    /// until the confirmed snapshot stops changing (a late layout placement
    /// for a created table amends it).
    fn quiesce(&mut self, harness: &mut Harness, expected: &Shape, context: &str) {
        let want_dirty = self.undo_depth > 0;
        {
            let (state, editor, undo, project) =
                (&self.state, &self.editor, &self.undo, &self.project);
            let (can_undo, can_redo) = (self.undo_depth > 0, self.redo_depth > 0);
            harness.pump_until(&format!("{context}: surfaces to agree"), || {
                let observed = state
                    .current()
                    .map(|snapshot| shape_of(&snapshot.schemas, &snapshot.layout));
                observed.as_ref() == Some(expected)
                    && *editor.can_undo() == can_undo
                    && *editor.can_redo() == can_redo
                    && *undo.can_undo() == can_undo
                    && *undo.can_redo() == can_redo
            });
            // The observer-driven refresh is the only path that derives the
            // dirty state from the history in this composition.
            harness.pump_until(
                &format!("{context}: the dirty state to follow the history"),
                || *project.dirty() == want_dirty,
            );
        }
        let start = Instant::now();
        loop {
            let before = self.state.current().unwrap();
            harness.settle(4);
            let after = self.state.current().unwrap();
            let positioned = after.schemas.iter().all(|schema| {
                schema
                    .tables()
                    .iter()
                    .all(|table| after.layout.position_of(table.id()).is_some())
            });
            if positioned && before.version == after.version && before.layout == after.layout {
                return;
            }
            assert!(
                start.elapsed() < WAIT_BOUND,
                "{context}: the confirmed workspace never settled"
            );
        }
    }

    fn recorded(&mut self, key: &str) -> String {
        self.probe
            .pin_mut()
            .recorded(key)
            .unwrap_or_else(|| panic!("the probe never recorded {key:?}"))
    }

    fn undo_surfaces(&self) -> [bool; 4] {
        [
            *self.editor.can_undo(),
            *self.editor.can_redo(),
            *self.undo.can_undo(),
            *self.undo.can_redo(),
        ]
    }

    /// Hosts the shipped controller, makes the request and takes the
    /// decision, then waits for the project to go idle.
    fn host_request(
        &mut self,
        harness: &mut Harness,
        case: &Case,
    ) -> cxx::UniquePtr<QQmlApplicationEngine> {
        let picked = format!("file://{}", self.dir_b.path().display());
        let request = match case.request {
            Request::OpenMenu => "controller.openAction.trigger()".to_string(),
            Request::Recent => format!(
                "controller.openRecent({:?}, false)",
                self.dir_b.path().to_string_lossy()
            ),
        };
        let decision = match case.decision {
            Decision::None => "",
            Decision::Cancel => "controller.cancelClose()",
            Decision::Discard => "controller.confirmCloseDiscard()",
            Decision::SaveOk | Decision::SaveFail => "controller.confirmCloseSave()",
        };
        let qml = HOST_QML
            .replace("__PICKED__", &format!("{picked:?}"))
            .replace("__REQUEST__", &request)
            .replace("__DECISION__", decision);

        let mut engine = QQmlApplicationEngine::new();
        let Some(mut engine_pin) = engine.as_mut() else {
            panic!("QQmlApplicationEngine::new() returned a null pointer");
        };
        let mut initial_properties = QMap::<QMapPair_QString_QVariant>::default();
        initial_properties.insert(
            QString::from("translationBridge"),
            app::qobject_variant::qobject_to_qvariant(self.translation.pin_mut().upcast_pin()),
        );
        initial_properties.insert(
            QString::from("projectBridge"),
            app::qobject_variant::qobject_to_qvariant(self.project.pin_mut().upcast_pin()),
        );
        initial_properties.insert(
            QString::from("workspaceModel"),
            app::qobject_variant::qobject_to_qvariant(self.workspace.pin_mut().upcast_pin()),
        );
        initial_properties.insert(
            QString::from("probe"),
            app::qobject_variant::qobject_to_qvariant(self.probe.pin_mut().upcast_pin()),
        );
        engine_pin
            .as_mut()
            .set_initial_properties(&initial_properties);
        let loaded = Arc::new(Mutex::new(false));
        let loaded_flag = Arc::clone(&loaded);
        let _guard = engine_pin
            .as_mut()
            .on_object_created(move |_engine, qobject, _url| {
                *loaded_flag.lock().unwrap() = !qobject.is_null();
            });
        engine_pin.as_mut().load_data(
            &QByteArray::from(qml.as_bytes()),
            &QUrl::from("file:///project_replacement_host.qml"),
        );
        assert!(
            *loaded.lock().unwrap(),
            "the controller host document failed to load -- see stderr above for the QML \
             engine's own diagnostic"
        );

        let project = &self.project;
        harness.pump_until("the project to go idle", || !*project.busy());
        harness.settle(5);
        engine
    }
}

fn run_case(harness: &mut Harness, case: &Case) {
    let label = case.label();
    let mut world = World::load_a(harness);

    // Real edits, then real undos, each confirmed through the production
    // bridges. The oracle keeps one expected shape per history position.
    let mut stack = vec![pristine_a()];
    for index in 0..case.edits {
        let before = stack.last().unwrap().clone();
        let after = world.edit(harness, edit_for(case.kind, index), &before);
        stack.push(after);
        world.quiesce(
            harness,
            stack.last().unwrap(),
            &format!("{label}: edit {index}"),
        );
    }
    for step in 0..case.undos {
        world.undo_once();
        let expected = stack[stack.len() - 2 - step].clone();
        world.quiesce(harness, &expected, &format!("{label}: undo {step}"));
    }
    let at_request = stack[case.edits - case.undos].clone();
    assert_eq!(world.observed_shape(), at_request, "{label}: pre-request");
    let pending_work = case.edits > case.undos;
    assert_eq!(
        *world.project.dirty(),
        pending_work,
        "{label}: dirty before the request"
    );
    let snapshot_before = world.state.current().unwrap();
    let surfaces_before = world.undo_surfaces();

    let read_only = case.decision == Decision::SaveFail;
    if read_only {
        std::fs::set_permissions(world.dir_a.path(), std::fs::Permissions::from_mode(0o555))
            .unwrap();
    }
    let engine = world.host_request(harness, case);
    if read_only {
        // Restore before any assertion can panic so the tempdir always
        // cleans up.
        std::fs::set_permissions(world.dir_a.path(), std::fs::Permissions::from_mode(0o755))
            .unwrap();
    }

    // A prompt appears if and only if the oracle holds unsaved work, and no
    // folder picker opens before the decision.
    let prompts_after_request = world.recorded("prompts-after-request");
    let pickers_after_request = world.recorded("pickers-after-request");
    if pending_work {
        assert_eq!(prompts_after_request, "1", "{label}: prompt");
        assert_eq!(
            pickers_after_request, "0",
            "{label}: no picker before the decision"
        );
    } else {
        assert_eq!(
            prompts_after_request, "0",
            "{label}: no prompt for a clean project"
        );
    }
    let prompts = world.recorded("prompts");
    let pickers = world.recorded("pickers");
    let errors = world.recorded("errors");
    let loads = world.recorded("loads");
    assert_eq!(
        prompts,
        if pending_work { "1" } else { "0" },
        "{label}: prompts"
    );
    assert_eq!(
        world.recorded("pending-close"),
        "",
        "{label}: pending close"
    );
    assert_eq!(
        world.recorded("pending-open"),
        "",
        "{label}: pending open path"
    );

    let kept = matches!(case.decision, Decision::Cancel | Decision::SaveFail);
    if kept {
        assert_eq!(loads, "0", "{label}: nothing loads");
        assert_eq!(pickers, "0", "{label}: no picker");
        assert_eq!(
            errors,
            if case.decision == Decision::SaveFail {
                "1"
            } else {
                "0"
            },
            "{label}: errors"
        );
        let after = world.state.current().unwrap();
        assert_eq!(
            after.schemas, snapshot_before.schemas,
            "{label}: schemas kept"
        );
        assert_eq!(after.layout, snapshot_before.layout, "{label}: layout kept");
        assert_eq!(
            after.version, snapshot_before.version,
            "{label}: version kept"
        );
        assert_eq!(world.observed_shape(), at_request, "{label}: shape kept");
        assert!(*world.project.has_project(), "{label}: project stays open");
        assert!(*world.project.dirty(), "{label}: stays dirty");
        assert_eq!(world.undo_surfaces(), surfaces_before, "{label}: undo kept");
        assert_eq!(
            world.service.directory().as_deref(),
            Some(world.dir_a.path()),
            "{label}: still the same project"
        );
        assert_eq!(
            disk_shape(world.dir_a.path()),
            pristine_a(),
            "{label}: nothing written"
        );
    } else {
        assert_eq!(loads, "1", "{label}: B loads once");
        assert_eq!(errors, "0", "{label}: no error");
        assert_eq!(
            pickers,
            if case.request == Request::OpenMenu {
                "1"
            } else {
                "0"
            },
            "{label}: pickers"
        );
        assert_eq!(
            world.observed_shape(),
            pristine_b(),
            "{label}: B is the state"
        );
        assert!(*world.project.has_project(), "{label}: B is open");
        assert!(!*world.project.dirty(), "{label}: B is clean");
        assert_eq!(
            world.service.directory().as_deref(),
            Some(world.dir_b.path()),
            "{label}: B's directory"
        );
        let editor = &world.editor;
        let undo = &world.undo;
        harness.pump_until(&format!("{label}: undo and redo to clear"), || {
            !*editor.can_undo() && !*editor.can_redo() && !*undo.can_undo() && !*undo.can_redo()
        });
        assert!(
            !world.state.can_undo() && !world.state.can_redo(),
            "{label}: history"
        );
        // A save writes the pre-request snapshot; every other path leaves A
        // as it was.
        let expected_disk = if case.decision == Decision::SaveOk {
            at_request
        } else {
            pristine_a()
        };
        assert_eq!(
            disk_shape(world.dir_a.path()),
            expected_disk,
            "{label}: disk A"
        );
        assert_eq!(
            disk_shape(world.dir_b.path()),
            pristine_b(),
            "{label}: disk B"
        );
    }
    drop(engine);
}

#[test]
fn replacing_a_project_that_holds_loaded_and_edited_work_asks_first() {
    let mut harness = Harness::new();
    let cases = enumerate_cases();
    assert_eq!(cases.len(), MATRIX_CASES, "the enumerated matrix changed");
    let root = running_as_root();
    let mut executed = 0;
    for case in &cases {
        if root && case.decision == Decision::SaveFail {
            continue;
        }
        run_case(&mut harness, case);
        executed += 1;
    }
    if root {
        eprintln!(
            "skipped the read-only-directory legs: running as root bypasses the permission check"
        );
    }
    assert!(
        executed > BASELINE_SCENARIOS,
        "the driven range must beat the {BASELINE_SCENARIOS}-scenario baseline, ran {executed}"
    );
}
