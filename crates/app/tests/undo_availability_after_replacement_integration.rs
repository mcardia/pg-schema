//! Undo and Redo availability after the project is replaced.
//!
//! `ConfirmedWorkspace::install` replaces the whole workspace (an import, a
//! project load), so both undo surfaces -- `EditSessionBridge` and
//! `UndoHistoryBridge`, each refreshed only through the workspace observer --
//! must read an empty history afterwards. This binary owns one Qt application
//! and one `#[test]`, like every sibling integration file
//! (`confirmed_workspace_load_generation_integration.rs`'s module doc has the
//! rationale).
//!
//! The test has two parts. Two fixed legs pin the reported shapes (a load
//! over an edited session, an import over an undone session). A seeded walk
//! then drives the whole range: every seed performs a fixed number of
//! operations (import of one of three schema shapes, `save_as`, load, close,
//! rename, create table, undo and redo through both entry points), and after
//! every operation plus settling both bridges' `canUndo`/`canRedo` must match
//! the test's own undo/redo depth counters. The counters are the independent
//! oracle: they know nothing of `ConfirmedWorkspace`.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app::layout_jobs::LayoutJobRunner;
use app::project_service::{ProjectService, WorkingProject};
use app::project_wiring::{ProjectServicePort, wire_confirmed_workspace};
use cxx_qt::Threading;
use cxx_qt_lib::{QByteArray, QGuiApplication, QQmlApplicationEngine, QString, QUrl};
use pg_schema_core::editing::EditOperationService;
use pg_schema_core::layout::LayoutSnapshot;
use pg_schema_core::model::{EntityId, ObjectName, RowSecurity, SchemaModel, Table};
use pg_schema_core::workspace_state::WorkspaceState;
use ui::confirmed_workspace::ConfirmedWorkspace;
use ui::edit_session_bridge::qobject::EditSessionBridge;
use ui::project_bridge::qobject::ProjectBridge;
use ui::project_ops::InMemoryProject;
use ui::undo_bridge::qobject::UndoHistoryBridge;
use ui::workspace_model::qobject::WorkspaceModel;

const SEEDS: u64 = 100;
const OPERATIONS_PER_SEED: usize = 60;
/// The case count to beat: the operations the pre-existing driven range ran.
const BASELINE_OPERATIONS: usize = 96;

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

/// One of three schema shapes, every id and name unique per `n`, so no import
/// ever equals the model it replaces (an identical re-import keeps history by
/// design and is outside this oracle).
fn schema_set(kind: usize, n: usize) -> Vec<SchemaModel> {
    match kind % 3 {
        0 => vec![schema(
            &format!("sch_{n}"),
            &format!("only{n}"),
            vec![table(&format!("t_{n}_a"), "a")],
        )],
        1 => vec![schema(
            &format!("sch_{n}"),
            &format!("wide{n}"),
            vec![
                table(&format!("t_{n}_a"), "a"),
                table(&format!("t_{n}_b"), "b"),
                table(&format!("t_{n}_c"), "c"),
            ],
        )],
        _ => vec![
            schema(
                &format!("sch_{n}_x"),
                &format!("left{n}"),
                vec![table(&format!("t_{n}_x"), "x")],
            ),
            schema(&format!("sch_{n}_y"), &format!("right{n}"), vec![]),
        ],
    }
}

struct Session {
    service: Arc<ProjectService>,
    workspace: cxx::UniquePtr<WorkspaceModel>,
    editor: cxx::UniquePtr<EditSessionBridge>,
    project: cxx::UniquePtr<ProjectBridge>,
    undo: cxx::UniquePtr<UndoHistoryBridge>,
    state: ConfirmedWorkspace,
    directory: tempfile::TempDir,
    // Test-side oracle: how many undo and redo steps the user can take.
    undo_depth: usize,
    redo_depth: usize,
    open: bool,
    saved: bool,
    next_import: usize,
    next_name: usize,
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
            &QUrl::from("file:///undo_availability_timer.qml"),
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
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "timed out waiting for {what}"
            );
            self.app.pin_mut().exec();
        }
    }
}

impl Session {
    fn new() -> Self {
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
        Self {
            service,
            workspace,
            editor,
            project,
            undo,
            state,
            directory: tempfile::tempdir().unwrap(),
            undo_depth: 0,
            redo_depth: 0,
            open: false,
            saved: false,
            next_import: 0,
            next_name: 0,
        }
    }

    fn directory(&self) -> QString {
        QString::from(self.directory.path().to_str().unwrap())
    }

    fn fresh_name(&mut self, prefix: &str) -> String {
        self.next_name += 1;
        format!("{prefix}{}", self.next_name)
    }

    fn wait_idle(&mut self, harness: &mut Harness) {
        let project = &self.project;
        harness.pump_until("project idle", || !*project.busy());
    }

    fn import(&mut self, harness: &mut Harness, kind: usize) {
        self.next_import += 1;
        let schemas = schema_set(kind, self.next_import);
        self.service.set_working(WorkingProject::new(
            schemas.clone(),
            vec![],
            LayoutSnapshot::new(),
        ));
        self.workspace.pin_mut().set_extensions(vec![]);
        self.workspace.pin_mut().set_model(schemas.clone());
        self.editor
            .pin_mut()
            .bind_service(EditOperationService::new(schemas, vec![]));
        self.project.pin_mut().notify_imported();
        self.undo_depth = 0;
        self.redo_depth = 0;
        self.open = true;
        harness.settle(3);
    }

    fn save_as(&mut self, harness: &mut Harness) {
        let target = self.directory();
        self.project.pin_mut().save_as(&target, true);
        self.wait_idle(harness);
        harness.settle(3);
        self.saved = true;
    }

    fn load(&mut self, harness: &mut Harness) {
        let target = self.directory();
        self.project.pin_mut().load(&target);
        self.wait_idle(harness);
        harness.settle(3);
        self.undo_depth = 0;
        self.redo_depth = 0;
        self.open = true;
    }

    fn close(&mut self, harness: &mut Harness) {
        self.project.pin_mut().close_project();
        harness.settle(3);
        self.undo_depth = 0;
        self.redo_depth = 0;
        self.open = false;
    }

    fn first_schema_name(&self) -> String {
        self.state.current().unwrap().schemas[0]
            .name()
            .as_str()
            .to_string()
    }

    /// Loads `name` into the editor, waiting for a load's queued rebind to
    /// land first.
    fn open_schema_draft(&mut self, harness: &mut Harness, name: &str) {
        let start = Instant::now();
        loop {
            if self.editor.pin_mut().load_schema(&QString::from(name)) {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "the editor never bound the schema {name}"
            );
            harness.settle(1);
        }
    }

    fn open_table_draft(&mut self, harness: &mut Harness, schema_name: &str) {
        let start = Instant::now();
        loop {
            if self
                .editor
                .pin_mut()
                .load_create_table(&QString::from(schema_name))
            {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "the editor never bound the schema {schema_name}"
            );
            harness.settle(1);
        }
    }

    fn rename(&mut self, harness: &mut Harness) {
        let current = self.first_schema_name();
        self.open_schema_draft(harness, &current);
        let name = self.fresh_name("renamed");
        self.editor.pin_mut().set_name(QString::from(name));
        assert!(self.editor.pin_mut().confirm(), "the rename must confirm");
        self.undo_depth += 1;
        self.redo_depth = 0;
        harness.settle(3);
    }

    fn create_table(&mut self, harness: &mut Harness) {
        let current = self.first_schema_name();
        self.open_table_draft(harness, &current);
        let name = self.fresh_name("made");
        self.editor.pin_mut().set_name(QString::from(name));
        assert!(
            self.editor.pin_mut().confirm(),
            "the table creation must confirm"
        );
        self.undo_depth += 1;
        self.redo_depth = 0;
        harness.settle(3);
    }

    fn undo(&mut self, harness: &mut Harness, through_editor: bool) {
        if through_editor {
            let restored = self.editor.pin_mut().undo();
            assert_eq!(restored, self.undo_depth > 0, "editor undo outcome");
        } else {
            self.undo.pin_mut().undo();
        }
        if self.undo_depth > 0 {
            self.undo_depth -= 1;
            self.redo_depth += 1;
        }
        harness.settle(3);
    }

    fn redo(&mut self, harness: &mut Harness, through_editor: bool) {
        if through_editor {
            let restored = self.editor.pin_mut().redo();
            assert_eq!(restored, self.redo_depth > 0, "editor redo outcome");
        } else {
            self.undo.pin_mut().redo();
        }
        if self.redo_depth > 0 {
            self.redo_depth -= 1;
            self.undo_depth += 1;
        }
        harness.settle(3);
    }

    fn assert_availability(&self, context: &str) {
        let want_undo = self.undo_depth > 0;
        let want_redo = self.redo_depth > 0;
        assert_eq!(
            self.state.can_undo(),
            want_undo,
            "{context}: workspace undo"
        );
        assert_eq!(
            self.state.can_redo(),
            want_redo,
            "{context}: workspace redo"
        );
        assert_eq!(
            *self.editor.can_undo(),
            want_undo,
            "{context}: EditSessionBridge.canUndo"
        );
        assert_eq!(
            *self.editor.can_redo(),
            want_redo,
            "{context}: EditSessionBridge.canRedo"
        );
        assert_eq!(
            *self.undo.can_undo(),
            want_undo,
            "{context}: UndoHistoryBridge.canUndo"
        );
        assert_eq!(
            *self.undo.can_redo(),
            want_redo,
            "{context}: UndoHistoryBridge.canRedo"
        );
    }
}

/// Deterministic xorshift64*: the walk needs a seedable source, not quality.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % bound
    }
}

/// Load leg: import, `save_as`, rename, load -- both bridges read an empty
/// history afterwards.
fn load_leg(harness: &mut Harness) {
    let mut session = Session::new();
    session.import(harness, 1);
    session.save_as(harness);
    session.rename(harness);
    session.assert_availability("load leg, before load");
    assert!(*session.undo.can_undo(), "sanity: the rename is undoable");
    session.load(harness);
    session.assert_availability("load leg, after load");
    assert!(!*session.editor.can_undo() && !*session.editor.can_redo());
    assert!(!*session.undo.can_undo() && !*session.undo.can_redo());
}

/// Import leg: rename, undo, import another schema -- both bridges read an
/// empty history afterwards, including Redo.
fn import_leg(harness: &mut Harness) {
    let mut session = Session::new();
    session.import(harness, 0);
    session.rename(harness);
    session.undo(harness, true);
    session.assert_availability("import leg, after undo");
    assert!(*session.undo.can_redo(), "sanity: the undo is redoable");
    session.import(harness, 2);
    session.assert_availability("import leg, after import");
    assert!(!*session.editor.can_undo() && !*session.editor.can_redo());
    assert!(!*session.undo.can_undo() && !*session.undo.can_redo());
}

fn walk(harness: &mut Harness, seed: u64) -> usize {
    let mut rng = Rng::new(seed);
    let mut session = Session::new();
    session.import(harness, rng.below(3));
    let mut executed = 0;
    while executed < OPERATIONS_PER_SEED {
        let pick = rng.below(100);
        let context = match pick {
            0..=11 => {
                session.import(harness, rng.below(3));
                "import"
            }
            12..=21 if session.open => {
                session.save_as(harness);
                "save_as"
            }
            22..=31 if session.saved => {
                session.load(harness);
                "load"
            }
            32..=36 => {
                session.close(harness);
                "close"
            }
            37..=51 if session.open => {
                session.rename(harness);
                "rename"
            }
            52..=66 if session.open => {
                session.create_table(harness);
                "create table"
            }
            67..=74 => {
                session.undo(harness, true);
                "editor undo"
            }
            75..=81 => {
                session.redo(harness, true);
                "editor redo"
            }
            82..=90 => {
                session.undo(harness, false);
                "bridge undo"
            }
            91..=99 => {
                session.redo(harness, false);
                "bridge redo"
            }
            _ => continue,
        };
        executed += 1;
        session.assert_availability(&format!("seed {seed} operation {executed} ({context})"));
    }
    executed
}

#[test]
fn undo_and_redo_are_unavailable_after_a_load_or_an_import_replaces_the_project() {
    let mut harness = Harness::new();
    load_leg(&mut harness);
    import_leg(&mut harness);

    let mut total = 0;
    for seed in 0..SEEDS {
        total += walk(&mut harness, seed);
    }
    assert!(
        total >= SEEDS as usize * OPERATIONS_PER_SEED && total > BASELINE_OPERATIONS,
        "the driven range must beat the {BASELINE_OPERATIONS}-operation baseline, ran {total}"
    );
}
