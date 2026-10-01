//! Undo back to the saved entry reads clean when a placement job finishes late.
//!
//! A fresh import places every schema through an off-thread job. A save made
//! before that job lands captures an empty layout. When the job lands after
//! a confirmed edit, and again after an undo back to the saved entry (the
//! restore re-places a schema whose confirmed layout is empty), it amends
//! the entry that is current at that moment. `specs/project-save-load/
//! spec.md` defines dirty as a comparison of the current version with the
//! last-saved version and states that undoing back to the exact last-saved
//! version clears it, so the amendment must keep the entry's version.
//!
//! The composition is the production one: a real `ProjectService`, a real
//! `LayoutJobRunner`, `wire_confirmed_workspace`, a real `EditSessionBridge`,
//! `ProjectBridge`, `UndoHistoryBridge` and `WorkspaceModel`. No
//! `notify_imported` shortcut hides the import-then-save race: the save is
//! requested before the event loop turns, so it captures the baseline before
//! the placement lands.
//!
//! Like every sibling integration file, this binary owns one Qt application
//! and one `#[test]` (`confirmed_workspace_load_generation_integration.rs`'s
//! module doc has the rationale). The test runs, in order:
//!
//! - the late-placement leg: import four tables, request `save_as`
//!   immediately, rename the schema, settle (dirty), undo, settle (clean, and
//!   the confirmed layout holds all four nodes);
//! - the empty-layout reopen leg: the directory that leg saved holds an
//!   empty layout, and loading it into a freshly wired workspace must still
//!   draw every table (the load rule places a schema whose saved layout is
//!   empty);
//! - the control leg: the same sequence with the placement landed before the
//!   save.
//!
//! The partial-layout reopen leg is not run. A partial saved layout needs a
//! schema whose saved layout holds some of its tables. Adding a table to a
//! schema whose layout is empty places the whole schema (the unit probe and
//! the driven enumeration in `crates/ui/src/confirmed_workspace.rs` measure
//! it), and every production caller of `commit_layout` commits a whole
//! schema, so the enumeration saves no partial layout.
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app::layout_jobs::LayoutJobRunner;
use app::project_service::{ProjectService, WorkingProject};
use app::project_wiring::{ProjectServicePort, wire_confirmed_workspace};
use cxx_qt::Threading;
use cxx_qt::casting::Upcast;
use cxx_qt_lib::{
    QByteArray, QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QString,
    QUrl,
};
use pg_schema_core::editing::EditOperationService;
use pg_schema_core::layout::LayoutSnapshot;
use pg_schema_core::model::{EntityId, ObjectName, RowSecurity, SchemaModel, Table};
use pg_schema_core::workspace_state::WorkspaceState;
use ui::confirmed_workspace::ConfirmedWorkspace;
use ui::edit_session_bridge::qobject::EditSessionBridge;
use ui::project_bridge::qobject::ProjectBridge;
use ui::project_ops::InMemoryProject;
use ui::qml_smoke_probe::qobject::QmlSmokeProbe;
use ui::undo_bridge::qobject::UndoHistoryBridge;
use ui::workspace_model::qobject::WorkspaceModel;

const WAIT_BOUND: Duration = Duration::from_secs(8);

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

fn four_tables() -> Vec<SchemaModel> {
    vec![SchemaModel::new(
        EntityId::new("sch_hr").unwrap(),
        ObjectName::new("hr").unwrap(),
        None,
        vec![],
        vec![],
        vec![],
        vec![],
        vec![
            table("t_a", "a"),
            table("t_b", "b"),
            table("t_c", "c"),
            table("t_d", "d"),
        ],
        vec![],
        vec![],
        vec![],
        vec![],
    )]
}

const TABLE_IDS: [&str; 4] = ["t_a", "t_b", "t_c", "t_d"];

/// Reports the node ids of one tab's table model through the probe, read
/// back through a `Repeater` delegate's `nodeId` role: the same rows
/// `DiagramCanvas.qml` draws.
const ROWS_QML: &str = r#"
import QtQuick
import PgSchema.ConnectionManagement 1.0

Item {
    id: host

    required property WorkspaceModel workspaceModel
    required property QmlSmokeProbe probe

    Repeater {
        id: rows

        model: host.workspaceModel.diagramTableModelFor(0)
        delegate: Item {
            required property string nodeId
        }
    }

    Timer {
        interval: 1
        running: true
        onTriggered: {
            var ids = [];
            for (var i = 0; i < rows.count; ++i)
                ids.push(rows.itemAt(i).nodeId);
            ids.sort();
            host.probe.record("rows", ids.join(","));
        }
    }
}
"#;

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
            &QUrl::from("file:///late_placement_timer.qml"),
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

/// One production composition.
struct World {
    service: Arc<ProjectService>,
    workspace: cxx::UniquePtr<WorkspaceModel>,
    editor: cxx::UniquePtr<EditSessionBridge>,
    project: cxx::UniquePtr<ProjectBridge>,
    undo: cxx::UniquePtr<UndoHistoryBridge>,
    state: ConfirmedWorkspace,
}

impl World {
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
        }
    }

    /// The import hand-off, without turning the event loop: every schema's
    /// placement job is submitted and none has landed yet.
    fn import(&mut self, schemas: Vec<SchemaModel>) {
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
    }

    /// Requests the save without waiting: the confirmed snapshot is captured
    /// at this call.
    fn request_save_as(&mut self, directory: &Path) {
        let target = QString::from(directory.to_str().unwrap());
        self.project.pin_mut().save_as(&target, true);
    }

    fn wait_idle(&mut self, harness: &mut Harness) {
        let project = &self.project;
        harness.pump_until("project idle", || !*project.busy());
    }

    fn rename_schema(&mut self, from: &str, to: &str) {
        assert!(
            self.editor.pin_mut().load_schema(&QString::from(from)),
            "the editor must bind the schema {from}"
        );
        self.editor.pin_mut().set_name(QString::from(to));
        assert!(self.editor.pin_mut().confirm(), "the rename must confirm");
    }

    fn undo_once(&mut self) {
        assert!(self.editor.pin_mut().undo(), "the undo must be available");
    }

    /// Dirty as the project bridge derives it from the confirmed version
    /// right now. Placement amends the confirmed snapshot without notifying
    /// an observer, so the property is re-derived explicitly: that is what
    /// every later refresh (a save, a close request) reads.
    fn dirty(&mut self) -> bool {
        self.project.pin_mut().refresh_dirty();
        let from_bridge = *self.project.dirty();
        let version = self.state.current().expect("a project is open").version;
        let from_service = self.service.is_dirty(&version);
        assert_eq!(
            from_bridge, from_service,
            "the bridge and the service derive the same dirty state"
        );
        from_bridge
    }

    fn confirmed_nodes(&self) -> usize {
        self.state
            .current()
            .expect("a project is open")
            .layout
            .node_count()
    }

    /// The node ids of the first tab's table model, read through QML.
    fn drawn_rows(&mut self, harness: &mut Harness) -> Vec<String> {
        let mut probe = QmlSmokeProbe::new();
        let mut engine = QQmlApplicationEngine::new();
        let Some(mut engine_pin) = engine.as_mut() else {
            panic!("QQmlApplicationEngine::new() returned a null pointer");
        };
        let mut initial_properties = QMap::<QMapPair_QString_QVariant>::default();
        initial_properties.insert(
            QString::from("workspaceModel"),
            app::qobject_variant::qobject_to_qvariant(self.workspace.pin_mut().upcast_pin()),
        );
        initial_properties.insert(
            QString::from("probe"),
            app::qobject_variant::qobject_to_qvariant(probe.pin_mut().upcast_pin()),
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
            &QByteArray::from(ROWS_QML.as_bytes()),
            &QUrl::from("file:///late_placement_rows.qml"),
        );
        assert!(
            *loaded.lock().unwrap(),
            "the rows document failed to load -- see stderr above for the QML engine's own \
             diagnostic"
        );
        let start = Instant::now();
        loop {
            if let Some(recorded) = probe.pin_mut().recorded("rows") {
                return recorded
                    .split(',')
                    .filter(|id| !id.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            assert!(
                start.elapsed() < WAIT_BOUND,
                "the rows document never reported"
            );
            harness.settle(1);
        }
    }
}

fn disk_layout_nodes(directory: &Path) -> usize {
    adapter_fs::load_project(directory)
        .unwrap()
        .layout()
        .node_count()
}

/// Import, save before the placement lands, rename, undo back to the saved
/// entry.
fn late_placement_leg(harness: &mut Harness, directory: &Path) {
    let mut world = World::new();
    world.import(four_tables());
    world.request_save_as(directory);
    world.rename_schema("hr", "staff");
    world.wait_idle(harness);
    harness.settle(4);
    assert_eq!(
        disk_layout_nodes(directory),
        0,
        "the save captured the baseline before the placement landed"
    );
    harness.pump_until("the placement of the renamed schema", || {
        world.confirmed_nodes() == TABLE_IDS.len()
    });
    harness.settle(3);
    assert!(world.dirty(), "an edit after the save is dirty");

    world.undo_once();
    harness.pump_until("the placement after the undo", || {
        world.confirmed_nodes() == TABLE_IDS.len()
    });
    harness.settle(4);
    assert_eq!(
        world.confirmed_nodes(),
        TABLE_IDS.len(),
        "the late placement reached the saved entry"
    );
    assert!(
        !world.dirty(),
        "undo back to the saved entry must clear the dirty state"
    );
    assert!(
        !world.state.can_undo() && world.state.can_redo(),
        "the placement pushed no undo step"
    );
    assert!(*world.undo.can_redo() && !*world.undo.can_undo());
    assert_eq!(
        disk_layout_nodes(directory),
        0,
        "the undo writes nothing: the saved directory keeps its empty layout"
    );
}

/// The directory the late-placement leg saved holds an empty layout. Loading
/// it into a freshly wired workspace must draw every table of the loaded
/// model.
fn empty_layout_reopen_leg(harness: &mut Harness, directory: &Path) {
    assert_eq!(disk_layout_nodes(directory), 0, "sanity: an empty layout");
    let mut world = World::new();
    let target = QString::from(directory.to_str().unwrap());
    world.project.pin_mut().load(&target);
    world.wait_idle(harness);
    harness.settle(3);
    assert!(*world.project.has_project(), "the saved project loads");

    let expected: Vec<String> = TABLE_IDS.iter().map(|id| id.to_string()).collect();
    let loaded: Vec<String> = {
        let mut ids: Vec<String> = world
            .state
            .current()
            .unwrap()
            .schemas
            .iter()
            .flat_map(|schema| {
                schema
                    .tables()
                    .iter()
                    .map(|table| table.id().as_str().to_string())
            })
            .collect();
        ids.sort();
        ids
    };
    assert_eq!(loaded, expected, "the loaded model holds every table");

    let start = Instant::now();
    loop {
        let rows = world.drawn_rows(harness);
        if rows == expected {
            break;
        }
        assert!(
            start.elapsed() < WAIT_BOUND,
            "every table must be drawn after reopening an empty saved layout, drawn: {rows:?}"
        );
        harness.settle(1);
    }
    assert!(!world.dirty(), "a freshly loaded project is clean");
}

/// The same sequence with the placement landed before the save.
fn control_leg(harness: &mut Harness) {
    let directory = tempfile::tempdir().unwrap();
    let mut world = World::new();
    world.import(four_tables());
    harness.pump_until("the initial placement", || {
        world.confirmed_nodes() == TABLE_IDS.len()
    });
    harness.settle(3);
    world.request_save_as(directory.path());
    world.wait_idle(harness);
    harness.settle(3);
    assert_eq!(
        disk_layout_nodes(directory.path()),
        TABLE_IDS.len(),
        "the save holds the placed layout"
    );
    assert!(!world.dirty(), "a saved project is clean");

    world.rename_schema("hr", "staff");
    harness.settle(4);
    assert!(world.dirty(), "an edit after the save is dirty");
    world.undo_once();
    harness.settle(4);
    assert!(!world.dirty(), "undo back to the saved entry is clean");
}

#[test]
fn undo_back_to_the_saved_entry_reads_clean_after_a_late_placement() {
    let mut harness = Harness::new();
    let directory = tempfile::tempdir().unwrap();
    late_placement_leg(&mut harness, directory.path());
    empty_layout_reopen_leg(&mut harness, directory.path());
    control_leg(&mut harness);
}
