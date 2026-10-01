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
    ///
    /// An amendment keeps the entry's version, in the history branch as in
    /// the baseline branch. Dirty is the comparison of the current version
    /// with the last-saved version, and undoing back to the exact
    /// last-saved entry must clear it, whether or not a placement job
    /// finished in between.
    pub fn initialize_layout(&self, layout: &LayoutSnapshot) {
        let mut state = self.lock();
        if let Some(mut snapshot) = state.history.current().cloned() {
            let mut changed = false;
            for position in layout.positions() {
                if snapshot.layout.position_of(position.entity_id()).is_none() {
                    snapshot.layout.set_position(position.clone());
                    changed = true;
                }
            }
            if changed {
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

    fn sales_layout() -> LayoutSnapshot {
        let mut layout = LayoutSnapshot::new();
        layout.set_position(NodePosition::new(
            EntityId::new("table2").unwrap(),
            Position::new(30.0, 40.0),
            false,
        ));
        layout
    }

    /// Undo lands on the entry the project was saved at, then a placement
    /// job that started before the commit finishes late and amends that
    /// entry. Dirty is the comparison of the current version with the
    /// last-saved version (`specs/project-save-load/spec.md`), and "Undo back
    /// to the exact last-saved version clears the dirty state": a placement
    /// completes the baseline, so it must not issue a new version.
    #[test]
    fn a_late_placement_amending_the_saved_entry_keeps_its_version() {
        let workspace = baseline_with_two_schemas();
        workspace.commit_layout_mode(pg_schema_core::layout::LayoutMode::Automatic);
        assert!(workspace.undo(), "sanity: the commit is undoable");
        let saved = workspace.current().unwrap().version;

        workspace.initialize_layout(&sales_layout());

        let current = workspace.current().unwrap();
        assert_eq!(
            current.version, saved,
            "the amended entry is still the saved entry"
        );
        assert_eq!(
            current
                .layout
                .position_of(&EntityId::new("table2").unwrap()),
            sales_layout().position_of(&EntityId::new("table2").unwrap()),
            "the late position is present"
        );
        assert!(!workspace.can_undo(), "the amendment pushed no step");
        assert!(workspace.can_redo(), "the redo entry survives");
    }

    /// The same contract on the entry a commit just made: the amendment
    /// keeps the entry's version and its undo and redo availability.
    #[test]
    fn a_late_placement_on_the_current_entry_keeps_its_version() {
        let workspace = baseline_with_two_schemas();
        workspace.commit_layout_mode(pg_schema_core::layout::LayoutMode::Automatic);
        let saved = workspace.current().unwrap().version;

        workspace.initialize_layout(&sales_layout());

        let current = workspace.current().unwrap();
        assert_eq!(
            current.version, saved,
            "the amended entry keeps its version"
        );
        assert_eq!(
            current
                .layout
                .position_of(&EntityId::new("table2").unwrap()),
            sales_layout().position_of(&EntityId::new("table2").unwrap()),
            "the late position is present"
        );
        assert!(workspace.can_undo());
        assert!(!workspace.can_redo());
    }

    // ---- The driven range ----------------------------------------------
    //
    // A seeded walk over the whole operation set. The oracle is a stack of
    // expected entries with a cursor and a fresh id per entry; it knows
    // nothing of the workspace's stamps, so a re-stamp the implementation
    // issues on an amendment cannot hide behind a comparison of the
    // implementation with itself. The oracle's dirty verdict is "the cursor
    // entry is not the entry the last save captured".

    use pg_schema_core::layout::LayoutMode;
    use std::collections::BTreeMap;

    /// The committed seed list: every seed in the range, in order.
    const SEEDS: std::ops::Range<u64> = 0..256;
    /// The case count to beat: the seeds the pre-existing check drove,
    /// against the implementation's own stamps.
    const BASELINE_SEEDS: u64 = 20;
    const OPERATIONS_PER_SEED: usize = 60;

    /// Deterministic xorshift64*: the walk needs a seedable source, not
    /// quality.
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

    /// One oracle entry: everything an operation changes, with nothing the
    /// placement engine decides except coordinates it chose itself.
    #[derive(Clone)]
    struct Entry {
        id: usize,
        names: [String; 2],
        tables: [Vec<String>; 2],
        /// Table id to (x, y, user-owned).
        positions: BTreeMap<String, (f64, f64, bool)>,
        mode: LayoutMode,
    }

    fn schema_for(index: usize, entry: &Entry) -> SchemaModel {
        use pg_schema_core::model::{ObjectName, RowSecurity, Table};
        let tables = entry.tables[index]
            .iter()
            .map(|id| {
                Table::new(
                    EntityId::new(id.as_str()).unwrap(),
                    ObjectName::new(format!("n_{id}")).unwrap(),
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
            })
            .collect();
        SchemaModel::new(
            EntityId::new(format!("schema{index}")).unwrap(),
            ObjectName::new(entry.names[index].as_str()).unwrap(),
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

    fn schemas_of(entry: &Entry) -> Vec<SchemaModel> {
        (0..2).map(|index| schema_for(index, entry)).collect()
    }

    fn node(id: &str, x: f64, y: f64, user_owned: bool) -> NodePosition {
        NodePosition::new(EntityId::new(id).unwrap(), Position::new(x, y), user_owned)
    }

    /// What a schema's own saved layout holds, as the load rule reads it
    /// (`DiagramLayoutController::restore_saved_layout`): nothing, some of
    /// its tables, or all of them.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Saved {
        Empty,
        Partial,
        Full,
    }

    fn classify(schema: &SchemaModel, layout: &LayoutSnapshot) -> Saved {
        let placed = schema
            .tables()
            .iter()
            .filter(|table| layout.position_of(table.id()).is_some())
            .count();
        if placed == 0 {
            Saved::Empty
        } else if placed == schema.tables().len() {
            Saved::Full
        } else {
            Saved::Partial
        }
    }

    struct SavedPoint {
        entry: usize,
        version: WorkspaceState,
        layout: LayoutSnapshot,
    }

    struct PendingJob {
        guard: WorkspaceGuard,
        nodes: Vec<String>,
    }

    /// What one or many walks measured.
    #[derive(Default)]
    struct Tally {
        operations: usize,
        saves: usize,
        /// Saves that wrote a partial layout for any schema.
        partial_saves: usize,
        amended_in_history: usize,
        amended_in_baseline: usize,
        undos: usize,
        redos: usize,
        /// States that read clean while the layout captured at the last
        /// save differs from the current layout, per schema, by the saved
        /// classification of that schema: empty, partial, full.
        clean_differing: [usize; 3],
    }

    impl Tally {
        fn add(&mut self, other: &Tally) {
            self.operations += other.operations;
            self.saves += other.saves;
            self.partial_saves += other.partial_saves;
            self.amended_in_history += other.amended_in_history;
            self.amended_in_baseline += other.amended_in_baseline;
            self.undos += other.undos;
            self.redos += other.redos;
            for (total, one) in self.clean_differing.iter_mut().zip(other.clean_differing) {
                *total += one;
            }
        }
    }

    struct Walk {
        seed: u64,
        workspace: ConfirmedWorkspace,
        stack: Vec<Entry>,
        cursor: usize,
        history_started: bool,
        saved: Option<SavedPoint>,
        pending: Vec<PendingJob>,
        fresh: usize,
        rng: Rng,
        tally: Tally,
    }

    impl Walk {
        fn new(seed: u64) -> Self {
            let first = Entry {
                id: 0,
                names: ["hr".to_string(), "sales".to_string()],
                tables: [
                    vec!["t0_a".to_string(), "t0_b".to_string()],
                    vec!["t1_a".to_string(), "t1_b".to_string()],
                ],
                positions: BTreeMap::new(),
                mode: LayoutMode::Preserve,
            };
            let workspace = ConfirmedWorkspace::default();
            workspace.install(schemas_of(&first), Vec::new(), LayoutSnapshot::new());
            let mut walk = Self {
                seed,
                workspace,
                stack: vec![first],
                cursor: 0,
                history_started: false,
                saved: None,
                pending: Vec::new(),
                fresh: 0,
                rng: Rng::new(seed),
                tally: Tally::default(),
            };
            // A fresh import starts one placement job per schema.
            walk.start_job(0);
            walk.start_job(1);
            walk
        }

        fn fresh(&mut self) -> usize {
            self.fresh += 1;
            self.fresh
        }

        fn coordinates(&mut self) -> (f64, f64) {
            let n = self.fresh() as f64;
            (10.0 * n, 20.0 * n + 0.5)
        }

        fn push_entry(&mut self, mut entry: Entry) {
            entry.id = self.fresh();
            self.stack.truncate(self.cursor + 1);
            self.stack.push(entry);
            self.cursor = self.stack.len() - 1;
            self.history_started = true;
        }

        fn rename(&mut self) {
            let schema = self.rng.below(2);
            let mut entry = self.stack[self.cursor].clone();
            entry.names[schema] = format!("renamed{}", self.fresh());
            self.workspace
                .commit_model(schemas_of(&entry), Vec::new(), &[]);
            self.push_entry(entry);
        }

        fn add_table(&mut self) {
            let schema = self.rng.below(2);
            let id = format!("t{schema}_{}", self.fresh());
            let mut entry = self.stack[self.cursor].clone();
            entry.tables[schema].push(id.clone());
            self.workspace.commit_model(
                schemas_of(&entry),
                Vec::new(),
                &[EntityId::new(id.as_str()).unwrap()],
            );
            // The placement engine chooses coordinates the oracle does not
            // predict: in preserve mode it places the nodes of the schema
            // that lack a position, in automatic mode every node of the
            // schema. The oracle checks the ownership flag and adopts the
            // coordinates; every other position must stay as it was.
            let actual = self.workspace.current().unwrap().layout;
            for table in entry.tables[schema].clone() {
                if entry.mode == LayoutMode::Automatic || !entry.positions.contains_key(&table) {
                    let placed = actual
                        .position_of(&EntityId::new(table.as_str()).unwrap())
                        .unwrap_or_else(|| {
                            panic!("seed {}: add-table must place {table}", self.seed)
                        });
                    assert!(!placed.user_owned(), "seed {}: engine-placed", self.seed);
                    entry
                        .positions
                        .insert(table, (placed.position().x, placed.position().y, false));
                }
            }
            self.push_entry(entry);
        }

        /// A drag commits its whole schema's layout, never one node alone:
        /// `DiagramLayoutController::commit_table_drag` commits
        /// `full_snapshot_for_reset` (total over the arrangement) plus the
        /// dragged node, restricted to the schema's own graph. Nodes the
        /// confirmed entry has not recorded yet carry the arrangement's
        /// engine-owned coordinates.
        fn move_node(&mut self) {
            let schema = self.rng.below(2);
            let mut entry = self.stack[self.cursor].clone();
            let dragged = entry.tables[schema][self.rng.below(entry.tables[schema].len())].clone();
            let mut layout = LayoutSnapshot::new();
            layout.set_layout_mode(entry.mode);
            for table in entry.tables[schema].clone() {
                let placed = if table == dragged {
                    let (x, y) = self.coordinates();
                    (x, y, true)
                } else if let Some(&recorded) = entry.positions.get(&table) {
                    recorded
                } else {
                    let (x, y) = self.coordinates();
                    (x, y, false)
                };
                layout.set_position(node(&table, placed.0, placed.1, placed.2));
                entry.positions.insert(table, placed);
            }
            self.workspace.commit_layout(layout);
            self.push_entry(entry);
        }

        fn toggle_mode(&mut self) {
            let mut entry = self.stack[self.cursor].clone();
            entry.mode = match entry.mode {
                LayoutMode::Preserve => LayoutMode::Automatic,
                LayoutMode::Automatic => LayoutMode::Preserve,
            };
            self.workspace.commit_layout_mode(entry.mode);
            self.push_entry(entry);
        }

        fn undo(&mut self) {
            let restored = self.workspace.undo();
            assert_eq!(
                restored,
                self.cursor > 0,
                "seed {}: undo outcome",
                self.seed
            );
            if restored {
                self.cursor -= 1;
                self.tally.undos += 1;
            }
        }

        fn redo(&mut self) {
            let restored = self.workspace.redo();
            assert_eq!(
                restored,
                self.cursor + 1 < self.stack.len(),
                "seed {}: redo outcome",
                self.seed
            );
            if restored {
                self.cursor += 1;
                self.tally.redos += 1;
            }
        }

        fn start_job(&mut self, schema: usize) {
            let guard = self
                .workspace
                .schema_guard(&EntityId::new(format!("schema{schema}")).unwrap());
            let nodes = self.stack[self.cursor].tables[schema].clone();
            self.pending.push(PendingJob { guard, nodes });
        }

        /// A placement job finishes, as `DiagramLayoutController::load_graph`'s
        /// completion does: only while its guard is current.
        fn deliver_job(&mut self) {
            if self.pending.is_empty() {
                return;
            }
            let index = self.rng.below(self.pending.len());
            let job = self.pending.swap_remove(index);
            if job.guard.is_current() {
                self.initialize(&job.nodes);
            }
        }

        /// A placement result for every node a schema holds now.
        fn direct_init(&mut self) {
            let schema = self.rng.below(2);
            let nodes = self.stack[self.cursor].tables[schema].clone();
            self.initialize(&nodes);
        }

        fn initialize(&mut self, nodes: &[String]) {
            let whole = self.workspace.guard();
            let per_schema: Vec<_> = (0..2)
                .map(|schema| {
                    self.workspace
                        .schema_guard(&EntityId::new(format!("schema{schema}")).unwrap())
                })
                .collect();
            let mut layout = LayoutSnapshot::new();
            let mut amended = false;
            for table in nodes {
                let (x, y) = self.coordinates();
                layout.set_position(node(table, x, y, false));
                let entry = &mut self.stack[self.cursor];
                if !entry.positions.contains_key(table) {
                    entry.positions.insert(table.clone(), (x, y, false));
                    amended = true;
                }
            }
            self.workspace.initialize_layout(&layout);
            if amended {
                if self.history_started {
                    self.tally.amended_in_history += 1;
                } else {
                    self.tally.amended_in_baseline += 1;
                }
            }
            assert!(
                whole.is_current() && per_schema.iter().all(WorkspaceGuard::is_current),
                "seed {}: an amendment issues no revision",
                self.seed
            );
        }

        fn save(&mut self) {
            let current = self.workspace.current().unwrap();
            self.tally.saves += 1;
            if current
                .schemas
                .iter()
                .any(|schema| classify(schema, &current.layout) == Saved::Partial)
            {
                self.tally.partial_saves += 1;
            }
            self.saved = Some(SavedPoint {
                entry: self.stack[self.cursor].id,
                version: current.version,
                layout: current.layout,
            });
        }

        fn step(&mut self) {
            match self.rng.below(100) {
                0..=11 => self.rename(),
                12..=23 => self.add_table(),
                24..=35 => self.move_node(),
                36..=43 => self.toggle_mode(),
                44..=57 => self.undo(),
                58..=67 => self.redo(),
                68..=71 => {
                    let schema = self.rng.below(2);
                    self.start_job(schema);
                }
                72..=83 => self.deliver_job(),
                84..=87 => self.direct_init(),
                _ => self.save(),
            }
            self.tally.operations += 1;
            self.check();
        }

        fn check(&mut self) {
            let seed = self.seed;
            let operation = self.tally.operations;
            let current = self.workspace.current().unwrap();
            let entry = &self.stack[self.cursor];
            assert_eq!(
                current.schemas,
                schemas_of(entry),
                "seed {seed} operation {operation}: model"
            );
            let positions: BTreeMap<String, (f64, f64, bool)> = current
                .layout
                .positions()
                .map(|placed| {
                    (
                        placed.entity_id().as_str().to_string(),
                        (
                            placed.position().x,
                            placed.position().y,
                            placed.user_owned(),
                        ),
                    )
                })
                .collect();
            assert_eq!(
                positions, entry.positions,
                "seed {seed} operation {operation}: positions"
            );
            assert_eq!(
                current.layout.layout_mode(),
                entry.mode,
                "seed {seed} operation {operation}: mode"
            );
            assert_eq!(
                self.workspace.can_undo(),
                self.cursor > 0,
                "seed {seed} operation {operation}: can_undo"
            );
            assert_eq!(
                self.workspace.can_redo(),
                self.cursor + 1 < self.stack.len(),
                "seed {seed} operation {operation}: can_redo"
            );
            let Some(saved) = &self.saved else {
                return;
            };
            assert_eq!(
                current.version != saved.version,
                entry.id != saved.entry,
                "seed {seed} operation {operation}: dirty is the cursor entry differing \
                 from the saved entry"
            );
            if current.version == saved.version && current.layout != saved.layout {
                for schema in &current.schemas {
                    if schema_layout(schema, &saved.layout)
                        != schema_layout(schema, &current.layout)
                    {
                        let class = classify(schema, &saved.layout);
                        self.tally.clean_differing[class as usize] += 1;
                    }
                }
            }
        }

        fn run(seed: u64) -> Tally {
            let mut walk = Self::new(seed);
            for _ in 0..OPERATIONS_PER_SEED {
                walk.step();
            }
            walk.tally
        }
    }

    #[test]
    fn seeded_sequences_keep_every_entry_version_through_late_placements() {
        let mut total = Tally::default();
        let mut seeds = 0;
        for seed in SEEDS {
            total.add(&Walk::run(seed));
            seeds += 1;
        }
        eprintln!(
            "seeds={} operations={} saves={} partial_saves={} amended_in_history={} \
             amended_in_baseline={} undos={} redos={} clean_differing(empty,partial,full)={:?}",
            seeds,
            total.operations,
            total.saves,
            total.partial_saves,
            total.amended_in_history,
            total.amended_in_baseline,
            total.undos,
            total.redos,
            total.clean_differing
        );
        assert!(
            seeds > BASELINE_SEEDS,
            "the driven range must beat the {BASELINE_SEEDS}-seed baseline, ran {seeds}"
        );
        assert!(
            total.amended_in_history > 0 && total.amended_in_baseline > 0,
            "the walk must reach both branches of the amendment"
        );
        assert!(
            total.saves > 0 && total.undos > 0 && total.redos > 0,
            "the walk must save, undo and redo"
        );
        assert_eq!(
            total.clean_differing[Saved::Partial as usize],
            0,
            "no clean state may differ from a partial saved layout: a reopen would leave \
             tables undrawn"
        );
        assert_eq!(
            total.clean_differing[Saved::Full as usize],
            0,
            "no clean state may differ from a full saved layout"
        );
    }
}
