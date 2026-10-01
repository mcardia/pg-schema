//! Application-boundary paired snapshots shared by editing, diagrams and save.
//! The history remains the generic capped ADR-011 core service.

use std::sync::{Arc, Mutex};

use pg_schema_core::history::History;
use pg_schema_core::layout::{LayoutGraph, LayoutSnapshot};
use pg_schema_core::model::{EntityId, Extension, SchemaModel};
use pg_schema_core::workspace_state::{
    AggregateId, LayoutVersion, ModelVersion, Stamp, WorkspaceState,
};

#[derive(Clone, Debug)]
pub struct ConfirmedSnapshot {
    pub schemas: Vec<SchemaModel>,
    pub extensions: Vec<Extension>,
    pub layout: LayoutSnapshot,
    pub version: WorkspaceState,
}

type Observer = Arc<dyn Fn(bool) + Send + Sync>;

#[derive(Default)]
struct State {
    revision: u64,
    schema_revisions: std::collections::BTreeMap<AggregateId, u64>,
    generation: u64,
    baseline: Option<ConfirmedSnapshot>,
    history: History<ConfirmedSnapshot>,
    serial: u64,
    observer: Option<Observer>,
}

/// One shared owner; callbacks run only after releasing the state lock.
#[derive(Clone, Default)]
pub struct ConfirmedWorkspace(Arc<Mutex<State>>);

impl ConfirmedWorkspace {
    /// Every method here locks briefly, mutates or reads a few fields,
    /// and unlocks before ever invoking `observer` ([`Self::push`]'s and
    /// [`Self::restore`]'s own doc) — no I/O and no long-held critical
    /// section runs under this lock, so a poisoned mutex can only mean an
    /// earlier panic already corrupted process state elsewhere;
    /// propagating that as a panic here is the true-invariant case
    /// `docs/standards/logging-errors.md` permits `expect` for, mirroring
    /// `crate::project_ops::InMemoryProject`'s own identical
    /// `"... mutex poisoned"` convention for the same reason.
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().expect("confirmed workspace mutex poisoned")
    }

    pub fn observe(&self, observer: Observer) {
        self.lock().observer = Some(observer);
    }

    pub fn current(&self) -> Option<ConfirmedSnapshot> {
        let state = self.lock();
        state.history.current().or(state.baseline.as_ref()).cloned()
    }

    pub fn can_undo(&self) -> bool {
        self.lock().history.can_undo()
    }
    pub fn can_redo(&self) -> bool {
        self.lock().history.can_redo()
    }

    /// Replaces the whole workspace (an import, a project load) with a fresh
    /// baseline and an empty history, then notifies the observer once with
    /// `restore = false` -- after releasing the state lock, like every
    /// other notifying method. Not a restore: `set_model` and the binder
    /// rebuild the diagram controllers themselves, so `restore = true`
    /// would re-configure retired controllers into the new generation. The
    /// notification is what re-derives every observer-driven surface
    /// (undo availability, dirty state) over the empty history.
    pub fn install(
        &self,
        schemas: Vec<SchemaModel>,
        extensions: Vec<Extension>,
        layout: LayoutSnapshot,
    ) {
        let observer = {
            let mut state = self.lock();
            state.generation += 1;
            state.revision += 1;
            state.history = History::new();
            state.serial += 1;
            let mut snapshot = ConfirmedSnapshot {
                schemas,
                extensions,
                layout,
                version: WorkspaceState::new(),
            };
            snapshot.version = version(&snapshot, None, state.serial);
            state.baseline = Some(snapshot);
            state.observer.clone()
        };
        if let Some(observer) = observer {
            observer(false);
        }
    }

    /// Close project: releases the baseline and every history entry, so
    /// [`Self::current`] becomes `None` — there is no project left to be
    /// the current (or the baseline) state of. Bumps `generation` and
    /// `revision`, exactly like [`Self::install`], so every outstanding
    /// [`WorkspaceGuard`] (a queued background job from the now-closed
    /// project — an in-flight save/load completion, a late initial
    /// placement) reads `is_current() == false` and drops its result
    /// instead of resurrecting a phantom project. Notifies the observer
    /// with `restore = true` — the same signal `undo`/`redo` use to mean
    /// "this bridge's own retained state must re-derive from the shared
    /// workspace" ([`Self::install`] notifies with `restore = false`
    /// instead, because `set_model` and the binder rebuild the views
    /// themselves) — so
    /// [`crate::edit_session_bridge::qobject::EditSessionBridge::
    /// refresh_confirmed_workspace`] re-applies [`Self::current`] (now
    /// `None`, so an empty model) onto its own live service instead of
    /// keeping the closed project's schemas. A no-op survives cleanly:
    /// clearing an already-empty (or never-installed) workspace still
    /// leaves `current()` `None`.
    pub fn clear(&self) {
        let observer = {
            let mut state = self.lock();
            state.generation += 1;
            state.revision += 1;
            state.baseline = None;
            state.history = History::new();
            state.observer.clone()
        };
        if let Some(observer) = observer {
            observer(true);
        }
    }

    /// Off-thread initial placement completes the baseline, not an undo
    /// step. Each schema's own placement job (`DiagramLayoutController::
    /// load_graph`'s completion) calls this independently and
    /// asynchronously, so a confirmed change in one already-placed schema
    /// may land before another schema's own placement finishes. That later
    /// call still amends the *current* entry in place — via
    /// [`History::replace_current`], never [`History::push`] — so its
    /// positions reach the confirmed (and therefore saveable) snapshot
    /// without becoming a separate, spurious undo-able step: undoing the
    /// earlier commit must land on the state before it, not on this
    /// bookkeeping.
    pub fn initialize_layout(&self, layout: &LayoutSnapshot) {
        let mut state = self.lock();
        if let Some(current) = state.history.current().cloned() {
            let mut snapshot = current.clone();
            let mut changed = false;
            for position in layout.positions() {
                if snapshot.layout.position_of(position.entity_id()).is_none() {
                    snapshot.layout.set_position(position.clone());
                    changed = true;
                }
            }
            if changed {
                state.serial += 1;
                let serial = state.serial;
                snapshot.version = version(&snapshot, Some(&current), serial);
                state.history.replace_current(snapshot);
            }
            return;
        }
        if let Some(baseline) = &mut state.baseline {
            for position in layout.positions() {
                if baseline.layout.position_of(position.entity_id()).is_none() {
                    baseline.layout.set_position(position.clone());
                }
            }
        }
    }

    pub fn commit_model(
        &self,
        schemas: Vec<SchemaModel>,
        extensions: Vec<Extension>,
        changed: &[EntityId],
    ) {
        let Some(mut snapshot) = self.current() else {
            return;
        };
        snapshot.schemas = schemas;
        snapshot.extensions = extensions;
        let mut retained_layout = LayoutSnapshot::new();
        retained_layout.set_layout_mode(snapshot.layout.layout_mode());
        for schema in &snapshot.schemas {
            if let Ok(graph) = LayoutGraph::from_schema_model(schema) {
                for node in graph.nodes() {
                    if let Some(position) = snapshot.layout.position_of(node.id()) {
                        retained_layout.set_position(position.clone());
                    }
                }
            }
        }
        snapshot.layout = retained_layout;
        for schema in &snapshot.schemas {
            if let Ok(graph) = LayoutGraph::from_schema_model(schema)
                && changed.iter().any(|id| graph.node(id).is_some())
            {
                let placed = crate::diagram_canvas_state::snapshot_after_model_edit(
                    &graph,
                    &snapshot.layout,
                    changed,
                );
                for position in placed.positions() {
                    snapshot.layout.set_position(position.clone());
                }
            }
        }
        self.push(snapshot, true);
    }

    pub fn commit_layout(&self, layout: LayoutSnapshot) {
        let Some(mut snapshot) = self.current() else {
            return;
        };
        // A tab supplies its positions, retaining other schemas' positions.
        let mut merged = snapshot.layout.clone();
        merged.set_layout_mode(layout.layout_mode());
        let live_ids: std::collections::BTreeSet<_> = snapshot
            .schemas
            .iter()
            .filter_map(|schema| LayoutGraph::from_schema_model(schema).ok())
            .flat_map(|graph| {
                graph
                    .nodes()
                    .iter()
                    .map(|node| node.id().clone())
                    .collect::<Vec<_>>()
            })
            .collect();
        for position in layout.positions() {
            if live_ids.contains(position.entity_id()) {
                merged.set_position(position.clone());
            }
        }
        if merged == snapshot.layout {
            return;
        }
        snapshot.layout = merged;
        self.push(snapshot, false);
    }

    pub fn commit_layout_mode(&self, mode: pg_schema_core::layout::LayoutMode) {
        let Some(mut snapshot) = self.current() else {
            return;
        };
        if snapshot.layout.layout_mode() == mode {
            return;
        }
        snapshot.layout.set_layout_mode(mode);
        self.push(snapshot, true);
    }

    fn push(&self, mut snapshot: ConfirmedSnapshot, restore: bool) {
        let observer = {
            let mut state = self.lock();
            if state.history.is_empty()
                && let Some(baseline) = state.baseline.take()
            {
                state.history.push(baseline);
            }
            state.serial += 1;
            state.revision += 1;
            snapshot.version = version(&snapshot, state.history.current(), state.serial);
            let previous = state
                .history
                .current()
                .map(|snapshot| snapshot.version.clone())
                .unwrap_or_default();
            bump_schema_revisions(&mut state, &snapshot.version.changed_since(&previous));
            state.history.push(snapshot);
            state.observer.clone()
        };
        if let Some(observer) = observer {
            observer(restore);
        }
    }

    pub fn undo(&self) -> bool {
        self.restore(false)
    }
    pub fn redo(&self) -> bool {
        self.restore(true)
    }

    pub fn reset_to_baseline(&self) {
        let observer = {
            let mut state = self.lock();
            state.history.reset_to_baseline();
            state.observer.clone()
        };
        if let Some(observer) = observer {
            observer(false);
        }
    }

    pub fn generation(&self) -> u64 {
        self.lock().generation
    }

    pub fn guard(&self) -> WorkspaceGuard {
        let state = self.lock();
        WorkspaceGuard {
            workspace: Some(self.clone()),
            generation: state.generation,
            revision: state.revision,
            schema: None,
        }
    }

    pub fn schema_guard(&self, schema: &EntityId) -> WorkspaceGuard {
        let state = self.lock();
        let schema = AggregateId::new(schema.as_str());
        WorkspaceGuard {
            workspace: Some(self.clone()),
            generation: state.generation,
            revision: state
                .schema_revisions
                .get(&schema)
                .copied()
                .unwrap_or_default(),
            schema: Some(schema),
        }
    }

    fn restore(&self, redo: bool) -> bool {
        let observer = {
            let mut state = self.lock();
            let previous = state
                .history
                .current()
                .map(|snapshot| snapshot.version.clone())
                .unwrap_or_default();
            let restored = if redo {
                state.history.redo()
            } else {
                state.history.undo()
            };
            let Some(restored) = restored else {
                return false;
            };
            let changes = restored.version.changed_since(&previous);
            bump_schema_revisions(&mut state, &changes);
            state.revision += 1;
            state.observer.clone()
        };
        if let Some(observer) = observer {
            observer(true);
        }
        true
    }
}

/// Rejects a queued result after a newer confirmed state or project install.
#[derive(Clone, Default)]
pub struct WorkspaceGuard {
    workspace: Option<ConfirmedWorkspace>,
    generation: u64,
    revision: u64,
    schema: Option<AggregateId>,
}

impl WorkspaceGuard {
    pub fn is_current(&self) -> bool {
        self.workspace.as_ref().is_none_or(|workspace| {
            let state = workspace.lock();
            let revision = self.schema.as_ref().map_or(state.revision, |schema| {
                state
                    .schema_revisions
                    .get(schema)
                    .copied()
                    .unwrap_or_default()
            });
            state.generation == self.generation && revision == self.revision
        })
    }
}

fn bump_schema_revisions(
    state: &mut State,
    changes: &pg_schema_core::workspace_state::WorkspaceStateDiff,
) {
    for id in changes.model.union(&changes.layout) {
        *state.schema_revisions.entry(id.clone()).or_default() += 1;
    }
}

pub(crate) fn schema_layout(schema: &SchemaModel, layout: &LayoutSnapshot) -> LayoutSnapshot {
    let mut own = LayoutSnapshot::new();
    own.set_layout_mode(layout.layout_mode());
    if let Ok(graph) = LayoutGraph::from_schema_model(schema) {
        for node in graph.nodes() {
            if let Some(position) = layout.position_of(node.id()) {
                own.set_position(position.clone());
            }
        }
    }
    own
}

fn version(
    snapshot: &ConfirmedSnapshot,
    previous: Option<&ConfirmedSnapshot>,
    serial: u64,
) -> WorkspaceState {
    let mut model = ModelVersion::new();
    let mut layout = LayoutVersion::new();
    for schema in &snapshot.schemas {
        let id = AggregateId::new(schema.id().as_str());
        let old = previous
            .and_then(|previous| previous.schemas.iter().find(|old| old.id() == schema.id()));
        let model_stamp = previous
            .filter(|_| old == Some(schema))
            .and_then(|previous| previous.version.model.stamp_of(&id))
            .unwrap_or(Stamp::new(serial));
        let layout_stamp = previous
            .filter(|previous| {
                old.is_some_and(|old| {
                    schema_layout(old, &previous.layout) == schema_layout(schema, &snapshot.layout)
                })
            })
            .and_then(|previous| previous.version.layout.stamp_of(&id))
            .unwrap_or(Stamp::new(serial));
        model = model.set(id.clone(), model_stamp);
        layout = layout.set(id, layout_stamp);
    }
    let extensions = AggregateId::new("workspace:extensions");
    let stamp = previous
        .filter(|previous| previous.extensions == snapshot.extensions)
        .and_then(|previous| previous.version.model.stamp_of(&extensions))
        .unwrap_or(Stamp::new(serial));
    model = model.set(extensions, stamp);
    let mode = AggregateId::new("workspace:layout-mode");
    let stamp = previous
        .filter(|previous| previous.layout.layout_mode() == snapshot.layout.layout_mode())
        .and_then(|previous| previous.version.layout.stamp_of(&mode))
        .unwrap_or(Stamp::new(serial));
    layout = layout.set(mode, stamp);
    WorkspaceState { model, layout }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_schema_core::layout::{NodePosition, Position};

    fn baseline() -> ConfirmedWorkspace {
        use pg_schema_core::model::{ObjectName, RowSecurity, Table};
        let workspace = ConfirmedWorkspace::default();
        let table = Table::new(
            EntityId::new("table").unwrap(),
            ObjectName::new("people").unwrap(),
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
        );
        let schema = SchemaModel::new(
            EntityId::new("schema").unwrap(),
            ObjectName::new("hr").unwrap(),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![table],
            vec![],
            vec![],
            vec![],
            vec![],
        );
        workspace.install(vec![schema], Vec::new(), LayoutSnapshot::new());
        workspace
    }

    /// A second, independent schema (own table id, own schema id) beside
    /// [`baseline`]'s "hr" schema — a fresh multi-schema import, where each
    /// schema's own initial placement job completes independently and
    /// asynchronously.
    fn baseline_with_two_schemas() -> ConfirmedWorkspace {
        use pg_schema_core::model::{ObjectName, RowSecurity, Table};
        let workspace = ConfirmedWorkspace::default();
        let table1 = Table::new(
            EntityId::new("table").unwrap(),
            ObjectName::new("people").unwrap(),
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
        );
        let schema1 = SchemaModel::new(
            EntityId::new("schema").unwrap(),
            ObjectName::new("hr").unwrap(),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![table1],
            vec![],
            vec![],
            vec![],
            vec![],
        );
        let table2 = Table::new(
            EntityId::new("table2").unwrap(),
            ObjectName::new("orders").unwrap(),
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
        );
        let schema2 = SchemaModel::new(
            EntityId::new("schema2").unwrap(),
            ObjectName::new("sales").unwrap(),
            None,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![table2],
            vec![],
            vec![],
            vec![],
            vec![],
        );
        workspace.install(vec![schema1, schema2], Vec::new(), LayoutSnapshot::new());
        workspace
    }

    fn moved_layout() -> LayoutSnapshot {
        let mut layout = LayoutSnapshot::new();
        layout.set_position(NodePosition::new(
            EntityId::new("table").unwrap(),
            Position::new(10.0, 20.0),
            true,
        ));
        layout
    }

    #[test]
    fn clear_releases_the_current_snapshot_and_invalidates_outstanding_guards() {
        let workspace = baseline();
        workspace.commit_layout(moved_layout());
        let guard = workspace.guard();
        let schema_guard = workspace.schema_guard(&EntityId::new("schema").unwrap());
        assert!(workspace.can_undo(), "sanity: there is a real step to undo");

        workspace.clear();

        assert!(
            workspace.current().is_none(),
            "close must release the confirmed snapshot, not fall back to an empty baseline"
        );
        assert!(!workspace.can_undo());
        assert!(!workspace.can_redo());
        assert!(
            !guard.is_current(),
            "a background result queued before close must be stale after it"
        );
        assert!(
            !schema_guard.is_current(),
            "a per-schema background result queued before close must be stale after it too"
        );
    }

    /// `install` replaces the whole project, so every observer-driven
    /// surface (undo availability, dirty state) must re-derive: it notifies
    /// once with `restore = false` -- the diagram controllers are rebuilt
    /// by `set_model` and the binder, so a restore would re-configure
    /// retired controllers into the new generation -- and only after the
    /// state lock is released. The observer reads `can_undo()` from a
    /// spawned thread: a read blocked on the lock times out instead of
    /// hanging the test.
    #[test]
    fn install_notifies_the_observer_without_restore_after_releasing_the_lock() {
        use std::sync::mpsc;
        use std::time::Duration;

        let workspace = baseline();
        workspace.commit_layout(moved_layout());
        let (sender, receiver) = mpsc::channel::<(bool, Option<bool>)>();
        let probe = workspace.clone();
        workspace.observe(Arc::new(move |restore| {
            let reader = probe.clone();
            let (read_sender, read_receiver) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = read_sender.send(reader.can_undo());
            });
            let read = read_receiver.recv_timeout(Duration::from_secs(1)).ok();
            let _ = sender.send((restore, read));
        }));

        workspace.install(Vec::new(), Vec::new(), LayoutSnapshot::new());

        let records: Vec<_> = receiver.try_iter().collect();
        assert_eq!(
            records,
            vec![(false, Some(false))],
            "install notifies exactly once, with restore = false, outside the lock, \
             over an already-empty history"
        );
    }

    #[test]
    fn clear_on_a_never_installed_workspace_is_a_harmless_no_op() {
        let workspace = ConfirmedWorkspace::default();

        workspace.clear();

        assert!(workspace.current().is_none());
        assert!(!workspace.can_undo());
        assert!(!workspace.can_redo());
    }

    #[test]
    fn queued_layout_result_is_stale_after_undo_redo_even_at_same_version() {
        let workspace = baseline();
        workspace.commit_layout(moved_layout());
        let guard = workspace.guard();
        let schema_guard = workspace.schema_guard(&EntityId::new("schema").unwrap());
        let version = workspace.current().unwrap().version;
        assert!(workspace.undo());
        assert!(workspace.redo());
        assert_eq!(workspace.current().unwrap().version, version);
        assert!(!guard.is_current());
        assert!(!schema_guard.is_current());
    }

    #[test]
    fn queued_layout_result_is_stale_after_project_replacement() {
        let workspace = baseline();
        let guard = workspace.guard();
        workspace.install(Vec::new(), Vec::new(), LayoutSnapshot::new());
        assert!(!guard.is_current());
    }

    #[test]
    fn confirmed_deletion_prunes_layout_and_undo_restores_it() {
        let workspace = baseline();
        workspace.commit_layout(moved_layout());
        workspace.commit_model(Vec::new(), Vec::new(), &[]);
        assert_eq!(workspace.current().unwrap().layout.node_count(), 0);
        assert!(workspace.undo());
        assert_eq!(workspace.current().unwrap().layout, moved_layout());
    }

    /// A fresh multi-schema import: each schema's own auto-placement job
    /// (`DiagramLayoutController::load_graph`'s completion) calls
    /// `initialize_layout` independently, in whatever order the background
    /// runtime happens to finish them. If the user confirms an edit (or a
    /// drag) in one already-placed schema *before* another schema's own
    /// placement job has completed, that later job's positions must still
    /// reach the confirmed snapshot — not be silently dropped because a
    /// history entry already exists by the time it arrives.
    #[test]
    fn a_late_initial_layout_still_reaches_the_confirmed_snapshot_after_an_earlier_commit() {
        let workspace = baseline_with_two_schemas();
        // schema "hr"'s own initial placement lands first.
        workspace.initialize_layout(&moved_layout());
        // The user confirms a change in "hr" before "sales" has placed.
        workspace.commit_layout_mode(pg_schema_core::layout::LayoutMode::Automatic);

        // "sales"'s own initial placement lands late, after that commit.
        let mut sales_layout = LayoutSnapshot::new();
        sales_layout.set_position(NodePosition::new(
            EntityId::new("table2").unwrap(),
            Position::new(30.0, 40.0),
            false,
        ));
        workspace.initialize_layout(&sales_layout);

        let current = workspace.current().unwrap();
        assert_eq!(
            current
                .layout
                .position_of(&EntityId::new("table2").unwrap()),
            Some(&NodePosition::new(
                EntityId::new("table2").unwrap(),
                Position::new(30.0, 40.0),
                false
            )),
            "a late-arriving initial placement must not be lost once another \
             schema has already committed a change"
        );
        assert_eq!(
            current.layout.position_of(&EntityId::new("table").unwrap()),
            moved_layout().position_of(&EntityId::new("table").unwrap()),
            "the earlier schema's own already-recorded position must survive too"
        );
    }

    /// The late-arriving backfill above must not itself become a separate
    /// undo-able step: undoing the earlier commit must land on the state
    /// from before that commit, not on some intermediate state the
    /// asynchronous placement job introduced.
    #[test]
    fn a_late_initial_layout_does_not_introduce_its_own_undo_step() {
        let workspace = baseline_with_two_schemas();
        workspace.commit_layout_mode(pg_schema_core::layout::LayoutMode::Automatic);
        assert!(
            workspace.can_undo(),
            "sanity: the commit itself is undoable"
        );

        let mut sales_layout = LayoutSnapshot::new();
        sales_layout.set_position(NodePosition::new(
            EntityId::new("table2").unwrap(),
            Position::new(30.0, 40.0),
            false,
        ));
        workspace.initialize_layout(&sales_layout);

        assert!(
            workspace.undo(),
            "the one real commit must still be undoable"
        );
        assert!(
            !workspace.can_undo(),
            "a late initial placement must amend the current entry in place, not push a new \
             one on top of it -- otherwise undoing the real commit would land on an \
             intermediate state instead of the baseline"
        );
    }
}
